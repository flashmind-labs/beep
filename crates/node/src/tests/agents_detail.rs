use super::{End, ToolKind, project, slim, span};
use beep_proto::{
    AgentToolCall, FoldKind,
    node::agent::{Detail, Entry, EntryKind},
};
use serde_json::{Value, json};

fn tool(text: &str, name: Option<&str>, input: Value) -> Entry {
    let mut entry = Entry::new(EntryKind::Tool, text.into());
    entry.tool = Some(AgentToolCall {
        name: name.map(str::to_owned),
        input: Some(input.to_string()),
        result: Some("\"body\"".into()),
        call: 7,
        ..AgentToolCall::default()
    });
    entry
}

#[test]
fn closed_rows_keep_what_they_show() {
    let rows = [
        (
            "Edit src/a.rs [completed]\n[diff] src/a.rs +1 -1\n-old\n+new",
            "Edit src/a.rs [completed]\n[diff] src/a.rs +1 -1",
        ),
        (
            "Read shot.png [completed]\nbytes\n[image: image-ab]",
            "Read shot.png [completed]\n[image: image-ab]",
        ),
        (
            "Explore [completed]\n[steps] 2\n[step completed] Read a\n[agent] Explore\n\
             [session] subagent:claude:a:b\n[model] haiku\nThe answer\nexit 1",
            "Explore [completed]\n[steps] 2\n[step completed] Read a\n[agent] Explore\n\
             [session] subagent:claude:a:b\n[model] haiku",
        ),
        (
            "cargo test [failed]\nexit code: 2\nnoise\nerror, exited with code 101\nmore",
            "cargo test [failed]\nexit code: 2\nerror, exited with code 101",
        ),
        (
            "Beep: Send 1 file to build-box [in_progress]\n[sent] 1 9\nlog",
            "Beep: Send 1 file to build-box [in_progress]\n[sent] 1 9",
        ),
    ];

    for (full, kept) in rows {
        let entry = slim(&tool(
            full,
            Some("Bash"),
            json!({ "command": "x", "description": "d" }),
        ));
        let call = entry.tool.unwrap();
        assert_eq!(entry.text, kept);
        assert_eq!(call.input.as_deref(), Some(r#"{"description":"d"}"#));
        assert_eq!((call.result, call.omitted, call.call), (None, true, 7));
    }

    let wrapped = tool(
        "mcp__beep__agent_status [completed]",
        None,
        json!({
            "server": "beep",
            "tool": "agent_status",
            "arguments": { "id": "é".repeat(150), "machine": "build-box", "prompt": "long" },
        }),
    );
    let call = slim(&wrapped).tool.unwrap();
    let input: Value = serde_json::from_str(call.input.as_deref().unwrap()).unwrap();
    assert_eq!(
        input,
        json!({
            "server": "beep",
            "tool": "agent_status",
            "arguments": { "id": "é".repeat(100), "machine": "build-box" },
        })
    );
    assert!(call.omitted);

    // A cut path would name another folder.
    let deep = format!("/{}", "d".repeat(300));
    let paths = tool(
        "ls [completed]",
        Some("Bash"),
        json!({ "cwd": deep, "workdir": format!("/{}", "d".repeat(4096)) }),
    );
    let call = slim(&paths).tool.unwrap();
    assert_eq!(call.input, Some(json!({ "cwd": deep }).to_string()));
}

fn said(kind: EntryKind, text: &str) -> Entry {
    Entry::new(kind, text.into())
}

fn call(title: &str) -> Entry {
    tool(
        &format!("{title} [completed]\nout"),
        Some("Bash"),
        json!({}),
    )
}

/// Each entry as its kind, or its fold's kind and length.
fn shape(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| match &entry.fold {
            Some(fold) => format!("{:?}{}", fold.kind, fold.len),
            None => format!("{:?}", entry.kind).to_lowercase(),
        })
        .collect()
}

#[test]
fn a_finished_turn_folds_around_what_stays() {
    use EntryKind::{Agent, Other, Question, User};

    let mut entries = vec![
        said(User, "go"),
        said(Agent, "looking"),
        tool(
            "Edit /srv/project/src/a.rs [completed]\n[diff] .worktrees/x/b.rs +1 -0",
            Some("Edit"),
            json!({ "file_path": "/srv/project/src/a.rs" }),
        ),
        call("cd /srv/project/web && ls"),
        tool(
            "make [failed]\nexit 2",
            Some("Bash"),
            json!({ "cwd": "/srv/elsewhere" }),
        ),
        said(Question, "Allowed: rm"),
        tool(
            "make a [completed]",
            Some("Bash"),
            json!({ "cwd": "/srv/project/" }),
        ),
        call("make b"),
        said(Agent, "done"),
    ];
    entries[1].sent_at = Some(10);
    entries[4].sent_at = Some(20);

    let turns = project(&entries, 0, End::Done, Detail::Turns);
    assert_eq!(
        shape(&turns),
        ["user", "Turn4", "question", "Turn2", "agent"]
    );
    let fold = turns[1].fold.as_ref().unwrap();
    assert_eq!(
        (
            fold.messages,
            fold.commands,
            fold.edits,
            fold.failed_commands
        ),
        (1, 2, 1, 1)
    );
    assert_eq!(
        (fold.first, fold.started_at, fold.ended_at),
        (7, Some(10), Some(20))
    );
    assert_eq!(
        fold.folders,
        [
            "/srv/project/src/a.rs",
            ".worktrees/x",
            "/srv/project/src",
            "/srv/project/web"
        ]
    );
    assert_eq!(turns[3].fold.as_ref().unwrap().folders, ["/srv/project"]);
    let runs = project(&entries, 0, End::Done, Detail::Runs);
    assert_eq!(runs[2].fold.as_ref().unwrap().kind, FoldKind::Run);

    // A page that ends inside the turn shows what the whole turn shows.
    let by_position = |shown: Vec<Entry>| -> Vec<String> {
        shown
            .iter()
            .flat_map(|entry| match &entry.fold {
                Some(fold) => vec![String::new(); fold.len as usize],
                None => vec![entry.text.clone()],
            })
            .collect()
    };
    let mut cut = by_position(project(&entries[..3], 0, End::Cut, Detail::Turns));
    cut.extend(by_position(project(
        &entries[3..],
        3,
        End::Done,
        Detail::Turns,
    )));
    assert_eq!(cut, by_position(turns));

    let stopped = [
        said(User, "go"),
        call("a"),
        call("b"),
        said(Agent, "half way"),
        call("c"),
        said(Other, "Stopped by you"),
    ];
    assert_eq!(
        shape(&project(&stopped, 0, End::Done, Detail::Turns)),
        ["user", "Turn2", "agent", "tool", "other"]
    );
    assert_eq!(
        shape(&project(&stopped[..5], 0, End::Running, Detail::Turns)),
        ["user", "Run2", "agent", "tool"]
    );

    let failed = [
        said(User, "go"),
        said(Agent, "trying"),
        call("a"),
        tool("b [failed]\nexit 1", Some("Bash"), json!({})),
    ];
    assert_eq!(
        shape(&project(&failed, 0, End::Done, Detail::Turns)),
        ["user", "agent", "tool", "tool"]
    );

    let moved = [
        said(User, "go"),
        call("EnterWorktree"),
        call("worktree: Worktree switch"),
        call("git worktree list"),
        call("a"),
        call("b"),
        said(Agent, "done"),
    ];
    assert_eq!(
        shape(&project(&moved, 0, End::Done, Detail::Turns)),
        ["user", "tool", "tool", "tool", "Turn2", "agent"]
    );

    for detail in [Detail::Full, Detail::Slim, Detail::Runs, Detail::Turns] {
        for end in [End::Running, End::Done, End::Cut] {
            let spans: u64 = project(&entries, 0, end, detail).iter().map(span).sum();
            assert_eq!(spans, entries.len() as u64);
        }
    }
}

#[test]
fn tool_kinds_match_the_app() {
    #[derive(serde::Deserialize)]
    struct Case {
        text: String,
        kind: String,
    }

    let cases: Vec<Case> = serde_json::from_str(include_str!(
        "../../../../apps/desktop/tests/fixtures/tool-kinds.json"
    ))
    .unwrap();

    for case in cases {
        assert_eq!(
            ToolKind::of(&case.text).to_string(),
            case.kind,
            "{:?}",
            case.text
        );
    }
}
