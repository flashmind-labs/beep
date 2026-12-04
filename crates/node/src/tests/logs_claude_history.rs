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
