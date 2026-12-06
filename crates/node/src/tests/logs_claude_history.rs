use super::*;

fn user(text: &str) -> Entry {
    Entry::new(EntryKind::User, text.to_owned())
}

fn agent(text: &str) -> Entry {
    Entry::new(EntryKind::Agent, text.to_owned())
}

#[test]
fn repeated_messages_recover_the_prefix_before_the_replayed_suffix() {
    let native = vec![
        user("yes"),
        agent("Done"),
        user("Again"),
        agent("Ready"),
        user("yes"),
        agent("Done"),
    ];
    assert_eq!(prefix_len(&native, &native[4..]), Some(4));
    assert_eq!(prefix_len(&native, &native), Some(0));
}

#[test]
fn replayed_compaction_is_not_added_twice() {
    let native = vec![
        user("Original request"),
        agent("Original reply"),
        Entry::new(EntryKind::Compacted, "[conversation compacted]".into()),
        user("Continue"),
        agent("Done"),
    ];
    let replay = vec![
        Entry::new(EntryKind::Other, "Resumed after beep-node restarted".into()),
        user("<beep-context>Restored settings</beep-context>"),
        Entry::new(EntryKind::Compacted, "Conversation compacted".into()),
        user("Continue"),
        agent("Done"),
    ];
    assert_eq!(prefix_len(&native, &replay), Some(2));
}

#[test]
fn a_tool_only_replay_recovers_older_conversation() {
    let mut tool = Entry::new(EntryKind::Tool, "Inspect workspace".into());
    tool.tool = Some(AgentToolCall {
        name: Some("Bash".into()),
        input: Some(r#"{"command":"pwd"}"#.into()),
        ..AgentToolCall::default()
    });
    let native = vec![user("Inspect the project"), agent("Checking"), tool.clone()];
    tool.text = "pwd [completed]".into();
    tool.tool.as_mut().unwrap().result = Some("/srv/project".into());
    assert_eq!(prefix_len(&native, &[tool]), Some(2));
}

#[test]
fn replay_text_blocks_match_native_spacing_and_size_limits() {
    let native = vec![user("Original request"), agent("first\n\nsecond")];
    assert_eq!(prefix_len(&native, &[agent(" firstsecond ")]), Some(1));
    let long = "text ".repeat(2000);
    let native = vec![
        user("Original request"),
        agent(&cut(long.trim(), MAX_ENTRY)),
    ];
    assert_eq!(prefix_len(&native, &[agent(&long)]), Some(1));
}

fn thought(text: &str) -> Entry {
    Entry::new(EntryKind::Thought, text.to_owned())
}

#[test]
fn replies_joined_live_match_the_calls_the_log_keeps_apart() {
    // Two model calls while subagents run: the log keeps two replies, a live
    // session that saw nothing between them shows one.
    let step = Entry::new(EntryKind::Tool, "update_steps".into());
    let native = vec![
        user("Audit the app"),
        thought("Planning the audit"),
        agent("I have launched 6 audit subagents."),
        agent("Baseline checks pass."),
        thought("The first audit is back"),
        step.clone(),
        agent("Finished the first audit."),
    ];
    let replay = vec![
        thought("Planning the audit"),
        agent("I have launched 6 audit subagents.\n\nBaseline checks pass."),
        thought("The first audit is back"),
        step,
        agent("\n\nFinished the first audit."),
    ];
    assert_eq!(prefix_len(&native, &replay), Some(1));
}

#[test]
fn a_long_reply_joined_live_still_lines_up_past_its_cut() {
    let long = "a ".repeat(MAX_ENTRY);
    let native = vec![
        user("Audit the app"),
        agent(&cut(long.trim(), MAX_ENTRY)),
        agent("Baseline checks pass."),
        user("next"),
        agent("ok"),
    ];
    let replay = vec![
        agent(&format!("{long}\n\nBaseline checks pass.")),
        user("next"),
        agent("ok"),
    ];
    assert_eq!(prefix_len(&native, &replay), Some(1));
}

#[test]
fn a_picture_alone_at_the_start_of_the_tail_stays_in_the_tail() {
    let picture = "[image: image-k]";
    let native = vec![
        user("Look at this"),
        agent("Send it"),
        user(picture),
        agent("Here"),
        user("thanks"),
        agent("ok"),
    ];
    assert_eq!(prefix_len(&native, &native[2..]), Some(2));
}

#[test]
fn a_tail_that_starts_inside_a_run_of_replies_still_matches() {
    let native = vec![
        user("Audit the app"),
        agent("I have launched 6 audit subagents."),
        agent("Baseline checks pass."),
        thought("The first audit is back"),
        agent("Finished the first audit."),
    ];
    assert_eq!(prefix_len(&native, &native[2..]), Some(2));
}

#[test]
fn a_tail_that_does_not_line_up_starts_at_the_end_of_the_log() {
    let native = vec![
        user("Audit the app"),
        agent("Started"),
        user("Fix them"),
        agent("Fixing"),
        agent("Done"),
    ];
    let replay = vec![
        Entry::new(EntryKind::Other, "Resumed after beep-node restarted".into()),
        agent("Worded another way"),
        agent("Not in the log at all"),
    ];
    assert_eq!(prefix_len(&native, &replay), None);
    assert_eq!(
        replay_start(&native, &replay),
        ReplayStart {
            at: 3,
            guessed: true
        }
    );
}

#[test]
fn an_empty_replay_keeps_available_native_history() {
    let native = vec![user("Original request"), agent("Original reply")];
    assert_eq!(prefix_len(&native, &[]), Some(native.len()));
}

#[test]
fn long_adjacent_blocks_still_locate_the_replayed_prefix() {
    let first = "a".repeat(MAX_ENTRY - 2);
    let second = "b".repeat(10);
    let native = vec![
        user("Original request"),
        agent(&cut(&format!("{first}\n\n{second}"), MAX_ENTRY)),
    ];
    let replay = vec![agent(&format!("{first}{second}"))];
    assert_eq!(prefix_len(&native, &replay), Some(1));
}

#[test]
fn pages_reach_the_first_record_of_a_large_transcript() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    let mut file = std::io::BufWriter::new(File::create(&path).unwrap());
    let padding = "x".repeat(3500);
    for index in 0..5100 {
        writeln!(
            file,
            r#"{{"type":"user","message":{{"content":"Prompt {index}"}},"padding":"{padding}"}}"#
        )
        .unwrap();
    }
    file.flush().unwrap();
    let kept = Transcripts::new(1);
    let page = entries(&path, 2, None, &kept).unwrap().excerpt;
    assert_eq!(page.earlier, 5098);
    let first = entries(&path, 1, Some(1), &kept).unwrap().excerpt;
    assert_eq!(first.entries[0].text, "Prompt 0");
    assert_eq!(first.earlier, 0);
}

#[test]
fn parsed_transcripts_past_the_byte_limit_drop_the_least_recently_read() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str| {
        let path = dir.path().join(name);
        let lines: String = (0..200)
            .map(|n| format!("{{\"type\":\"user\",\"message\":{{\"content\":\"Prompt {n}\"}}}}\n"))
            .collect();
        std::fs::write(&path, lines).unwrap();
        path
    };
    let (one, two) = (write("one.jsonl"), write("two.jsonl"));
    let kept = Transcripts::within(8, 1);
    entries(&one, 1, None, &kept).unwrap();
    entries(&two, 1, None, &kept).unwrap();

    let slots = &crate::lock(&kept.kept).slots;
    assert!(!slots.contains_key(&one), "the older parse was dropped");
    assert!(slots.contains_key(&two), "the one just read stays");
}

#[test]
fn a_replay_starting_with_a_tool_aligns_with_a_file_that_keeps_no_tool_details() {
    let tool = |title: &str| {
        let mut entry = Entry::new(EntryKind::Tool, title.to_owned());
        entry.tool = Some(beep_proto::AgentToolCall {
            name: Some("Bash".into()),
            input: Some(title.into()),
            ..Default::default()
        });
        entry
    };
    let native = vec![
        user("one"),
        agent("two"),
        Entry::new(EntryKind::Tool, "ls".into()),
        user("three"),
        agent("four"),
        user("five"),
    ];
    let replay = [tool("ls"), user("three"), agent("four"), user("five")];
    assert_eq!(prefix_len(&native, &replay), Some(2));
}

#[test]
fn a_short_repeated_text_is_not_a_place_to_align() {
    let native = vec![user("yes"), agent("Done"), user("more"), agent("Ok")];
    let replay = [user("yes"), agent("Other"), user("x"), agent("y")];
    assert_eq!(prefix_len(&native, &replay), None);
}

#[test]
fn a_replay_that_starts_with_tools_lines_up_at_its_first_tool() {
    let tool = |title: &str| {
        let mut entry = Entry::new(EntryKind::Tool, title.to_owned());
        entry.tool = Some(beep_proto::AgentToolCall {
            name: Some("Bash".into()),
            input: Some(title.into()),
            ..Default::default()
        });
        entry
    };
    let bare = |title: &str| Entry::new(EntryKind::Tool, title.to_owned());
    let native = vec![
        user("one"),
        agent("two"),
        bare("ls"),
        bare("pwd"),
        user("three"),
        agent("four"),
        user("five"),
    ];
    let replay = [
        tool("ls"),
        tool("pwd"),
        user("three"),
        agent("four"),
        user("five"),
    ];
    assert_eq!(prefix_len(&native, &replay), Some(2));

    // Tools and one reply are too little to find the place by.
    assert_eq!(
        prefix_len(&native, &[tool("ls"), tool("pwd"), agent("four")]),
        None
    );
}

#[test]
fn replay_with_interleaved_extra_live_entries_aligns_on_shared_anchors() {
    let tool = |cmd: &str| {
        let mut entry = Entry::new(EntryKind::Tool, cmd.to_owned());
        entry.tool = Some(beep_proto::AgentToolCall {
            name: Some("exec".into()),
            input: Some(cmd.into()),
            ..Default::default()
        });
        entry
    };
    let native = vec![
        user("Audit the modules"),
        tool("ls src"),
        agent("Started five subagents"),
        user("Focus on the core ones"),
        agent("Module A landed"),
        agent("Module B landed"),
        agent("Module C landed"),
        user("did you check module D?"),
        agent("Yes, first pass done"),
        user("all done?"),
        agent("Not fully yet"),
    ];
    // Live tail has more entries than the whole file due to extra live-only
    // calls interleaved before and between the parent's messages.
    let replay = vec![
        tool("sub-1"),
        tool("sub-2"),
        tool("sub-3"),
        tool("sub-4"),
        tool("sub-5"),
        tool("sub-6"),
        agent("Module B landed"),
        tool("sub-7"),
        agent("Module C landed"),
        tool("sub-8"),
        user("did you check module D?"),
        tool("sub-9"),
        agent("Yes, first pass done"),
        tool("sub-10"),
        user("all done?"),
        tool("sub-11"),
        agent("Not fully yet"),
    ];
    assert_eq!(prefix_len(&native, &replay), None);
    assert_eq!(
        replay_start(&native, &replay),
        ReplayStart {
            at: 5,
            guessed: true,
        }
    );
}

#[test]
fn subsequence_alignment_prefers_newest_start_when_messages_repeat() {
    let native = vec![
        user("ok"),
        agent("ready"),
        user("middle"),
        user("ok"),
        agent("ready"),
        user("done"),
    ];
    let replay = vec![
        agent("live-only"),
        user("ok"),
        agent("live-only-2"),
        agent("ready"),
        agent("live-only-3"),
        user("done"),
    ];
    assert_eq!(
        replay_start(&native, &replay),
        ReplayStart {
            at: 3,
            guessed: true,
        }
    );
}

#[test]
fn saved_claude_start_agent_calls_keep_their_child_json() {
    let child_json = r#"{"id":"kid-1@build-box","key":"kid-1","harness":"agy","machine":"build-box","state":"working","title":"Run audit","last_message":"","files_changed":0,"question":null,"turns":0,"tokens":0,"cost_usd":null,"error":null}"#;
    let lines = [
        serde_json::json!({"type": "assistant", "message": {"role": "assistant", "content": [{
            "type": "tool_use", "id": "tu-1", "name": "mcp__beep__start_agent",
            "input": {"harness": "agy", "machine": "build-box", "prompt": "Run audit"}
        }]}}),
        serde_json::json!({"type": "user", "message": {"role": "user", "content": [{
            "type": "tool_result", "tool_use_id": "tu-1",
            "content": [{"type": "text", "text": child_json}]
        }]}}),
    ];
    let text = lines
        .iter()
        .map(serde_json::Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let digest = Digest::read(&text);
    assert_eq!(digest.entries.len(), 1);
    assert_eq!(
        digest.entries[0].text,
        format!("Beep: Start agy agent on build-box: Run audit\n{child_json}")
    );
}

#[test]
fn subsequence_alignment_subtracts_leading_skipped_tools() {
    let tool = |title: &str| {
        let mut entry = Entry::new(EntryKind::Tool, title.to_owned());
        entry.tool = Some(beep_proto::AgentToolCall {
            name: Some("Bash".into()),
            input: Some(title.into()),
            ..Default::default()
        });
        entry
    };
    let bare = |title: &str| Entry::new(EntryKind::Tool, title.to_owned());
    let native = vec![
        user("earlier"),
        agent("ok"),
        bare("rg a"),
        bare("rg b"),
        user("question"),
        agent("answer one"),
        agent("answer two"),
    ];
    let replay = vec![
        tool("rg a"),
        tool("rg b"),
        user("question"),
        agent("live-only note"),
        agent("answer one"),
        agent("answer two"),
    ];
    assert_eq!(prefix_len(&native, &replay), None);
    assert_eq!(
        replay_start(&native, &replay),
        ReplayStart {
            at: 2,
            guessed: true,
        }
    );

    // When the first anchor itself is live-only, do not back up across tools before it.
    let unmatched_head = vec![
        tool("rg a"),
        agent("live-only head"),
        user("question"),
        agent("answer one"),
        agent("answer two"),
    ];
    assert_eq!(
        replay_start(&native, &unmatched_head),
        ReplayStart {
            at: 4,
            guessed: true,
        }
    );
}

#[test]
fn short_tool_heavy_tail_aligns_near_the_end_without_duplicating_prompt() {
    let tool = |title: &str| {
        let mut entry = Entry::new(EntryKind::Tool, title.to_owned());
        entry.tool = Some(beep_proto::AgentToolCall {
            name: Some("Bash".into()),
            input: Some(title.into()),
            ..Default::default()
        });
        entry
    };
    let bare = |title: &str| Entry::new(EntryKind::Tool, title.to_owned());
    let native = vec![
        user("yes"),
        agent("first"),
        user("middle one"),
        agent("middle reply"),
        user("middle two"),
        agent("middle reply two"),
        bare("rg a"),
        bare("rg b"),
        bare("read meta"),
        user("what does rpc catch-up do?"),
        bare("read input"),
        bare("read wire"),
    ];
    // Fewer than MATCH_AT_LEAST non-tool anchors: prefix_len stays None, but
    // replay_start locates the short tail near the end instead of miscounting.
    let replay = vec![
        tool("rg a"),
        tool("rg b"),
        tool("read meta"),
        user("what does rpc catch-up do?"),
        tool("read input"),
    ];
    assert_eq!(prefix_len(&native, &replay), None);
    assert_eq!(
        replay_start(&native, &replay),
        ReplayStart {
            at: 6,
            guessed: true,
        }
    );

    // An old repeated short prompt must not match when an agent reply or newer
    // prompt follows it on disk, even only one turn earlier.
    let recent_turn = vec![
        user("earlier"),
        agent("done"),
        bare("rg a"),
        user("yes"),
        agent("ok"),
        bare("read a"),
        bare("read b"),
    ];
    let unflushed = vec![tool("read a"), tool("read b"), user("yes")];
    assert_eq!(
        replay_start(&recent_turn, &unflushed),
        ReplayStart {
            at: recent_turn.len() - unflushed.len(),
            guessed: true,
        }
    );

    // An in-flight thought flushed ahead of ACP still allows the short-tail match.
    let with_trailing_thought = vec![
        user("earlier"),
        agent("done"),
        bare("rg a"),
        user("what does rpc catch-up do?"),
        thought("checking block fetch"),
        bare("read input"),
    ];
    let replay_before_thought = vec![
        tool("rg a"),
        user("what does rpc catch-up do?"),
        tool("read input"),
    ];
    assert_eq!(
        replay_start(&with_trailing_thought, &replay_before_thought),
        ReplayStart {
            at: 2,
            guessed: true,
        }
    );
}
