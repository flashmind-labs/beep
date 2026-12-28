use super::{End, Tool, ToolKind, asks_user, project, slim, span};
use beep_proto::{
    AgentToolCall, Calls, FoldKind,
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

    let long = tool(
        "x [completed]",
        None,
        json!({ "cmd": ["a".repeat(199), "é", ""], "description": "é".repeat(150) }),
    );
    let call = slim(&long).tool.unwrap();
    let input: Value = serde_json::from_str(call.input.as_deref().unwrap()).unwrap();
    assert_eq!(
        input,
        json!({ "command": ["a".repeat(199)], "description": format!("{}…", "é".repeat(98)) })
    );

    let card = slim(&said(
        EntryKind::Tool,
        "Explore [completed]\n[steps] 0\n[diff] a.md +1 -0\n(changed b.md)",
    ));
    assert_eq!(card.text, "Explore [completed]\n[steps] 0");
    // With no id of its own the call matches nothing.
    assert_eq!(
        card.tool.map(|call| (call.omitted, call.call)),
        Some((true, 0))
    );

    // A cut path would name another folder.
    let deep = format!("/{}", "d".repeat(300));
    let paths = tool(
        "ls [completed]",
        Some("Bash"),
        json!({ "cwd": deep, "workdir": format!("/{}", "d".repeat(4096)) }),
    );
    let call = slim(&paths).tool.unwrap();
    assert_eq!(call.input, Some(json!({ "cwd": deep }).to_string()));

    // A question and its answer read without opening the row.
    let asked = tool(
        "Which login? [completed]\nUser has answered: the web one",
        Some("AskUserQuestion"),
        json!({ "questions": [{ "question": "Which login? ".repeat(40) }] }),
    );
    assert_eq!(slim(&asked), asked);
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
        call("cd /srv/project/web && cd sub && ls /dev/null"),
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

    let turns = project(&entries, End::Done, Detail::Turns);
    assert_eq!(
        shape(&turns),
        ["user", "Turn4", "question", "Run2", "agent"]
    );
    let fold = turns[1].fold.as_ref().unwrap();
    let counted = |calls, files, failed| Calls {
        calls,
        files,
        failed,
    };
    assert_eq!(
        (fold.messages, fold.commands, fold.edits),
        (1, counted(2, 2, 1), counted(1, 1, 0))
    );
    assert_eq!(fold.edited.as_deref(), Some("/srv/project/src"));
    assert_eq!(
        (fold.first, fold.started_at, fold.ended_at),
        (7, Some(10), Some(20))
    );
    assert_eq!(
        fold.folders,
        [
            ".worktrees/x",
            "/srv/project/src",
            "/srv/project/web",
            "sub"
        ]
    );
    assert_eq!(turns[3].fold.as_ref().unwrap().folders, ["/srv/project"]);
    let runs = project(&entries, End::Done, Detail::Runs);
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
    let mut cut = by_position(project(
        &entries[..3],
        End::Cut {
            call: true,
            message: true,
        },
        Detail::Turns,
    ));
    cut.extend(by_position(project(
        &entries[3..],
        End::Done,
        Detail::Turns,
    )));
    assert_eq!(cut, by_position(turns));

    // What the whole turn shows, its first part shows too.
    let first = |turn: &[Entry], at: usize| {
        let rest = &turn[at..];
        let end = End::Cut {
            call: rest.iter().any(|entry| entry.kind == EntryKind::Tool),
            message: rest.iter().any(|entry| entry.kind == Agent),
        };
        shape(&project(&turn[..at], end, Detail::Turns))
    };
    let broke = || tool("b [failed]\nexit 1", Some("Bash"), json!({}));
    assert_eq!(
        first(
            &[said(User, "go"), call("a"), broke(), said(Agent, "no")],
            3
        ),
        ["user", "tool", "tool"]
    );
    let half = [
        said(User, "go"),
        call("a"),
        said(Agent, "half"),
        call("b"),
        said(Other, "Stopped"),
    ];
    assert_eq!(first(&half, 3), ["user", "tool", "agent"]);
    let done = [
        said(User, "go"),
        call("a"),
        call("b"),
        said(Agent, "done"),
        said(Other, "note"),
    ];
    assert_eq!(first(&done, 4), ["user", "Run2", "agent"]);

    // An answer that goes on past the cut shows both parts.
    let split = [
        said(User, "go"),
        call("a"),
        call("b"),
        said(Agent, "part one"),
        said(Agent, "part two"),
    ];
    assert_eq!(first(&split, 4), ["user", "Run2", "agent"]);

    let stopped = [
        said(User, "go"),
        call("a"),
        call("b"),
        said(Agent, "half way"),
        call("c"),
        said(Other, "Stopped by you"),
    ];
    assert_eq!(
        shape(&project(&stopped, End::Done, Detail::Turns)),
        ["user", "Run2", "agent", "tool", "other"]
    );
    assert_eq!(
        shape(&project(&stopped[..5], End::Running, Detail::Turns)),
        ["user", "Run2", "agent", "tool"]
    );

    let failed = [
        said(User, "go"),
        said(Agent, "trying"),
        call("a"),
        tool("b [failed]\nexit 1", Some("Bash"), json!({})),
    ];
    assert_eq!(
        shape(&project(&failed, End::Done, Detail::Turns)),
        ["user", "agent", "tool", "tool"]
    );

    let moved = [
        said(User, "go"),
        call("EnterWorktree"),
        call("worktree: Worktree switch"),
        call("git worktree list"),
        call("Read docs/worktree.md"),
        call("a"),
        call("b"),
        said(Agent, "API Error: 500"),
        call("c"),
        said(Agent, "done"),
    ];
    assert_eq!(
        shape(&project(&moved, End::Done, Detail::Turns)),
        [
            "user", "tool", "tool", "tool", "tool", "Run2", "agent", "tool", "agent"
        ]
    );

    // A call that asks the user stays, by its name, its title or its input.
    let asked = |title: &str, name: Option<&str>, input: Value| {
        tool(&format!("{title} [completed]\nyes"), name, input)
    };
    let questions = [
        said(User, "go"),
        asked("Which one?", Some("AskUserQuestion"), json!({})),
        asked("Beep: Ask: Which one?", None, json!({})),
        asked(
            "mcp__beep__ask_user",
            Some("mcp__beep__ask_user"),
            json!({}),
        ),
        asked(
            "call_mcp_tool",
            Some("call_mcp_tool"),
            json!({ "ServerName": "beep", "ToolName": "ask_user" }),
        ),
        asked("request_user_input_async", None, json!({})),
        call("a"),
        call("b"),
        said(Agent, "done"),
    ];
    for (detail, fold) in [(Detail::Runs, "Run2"), (Detail::Turns, "Run2")] {
        assert_eq!(
            shape(&project(&questions, End::Done, detail)),
            [
                "user", "tool", "tool", "tool", "tool", "tool", fold, "agent"
            ]
        );
    }

    // With the session's own question after it, the call folds: once is enough.
    let shown = |line: &str, end: End| {
        let turn = [
            said(User, "go"),
            said(Agent, "one thing"),
            asked("Which one?", Some("AskUserQuestion"), json!({})),
            said(Question, line),
            said(Agent, "done"),
        ];
        let turn = match end {
            End::Cut { .. } => &turn[..3],
            End::Running | End::Done => &turn[..],
        };
        shape(&project(turn, end, Detail::Turns))
    };
    for line in ["Asked: Which one?", "Answered: the first"] {
        assert_eq!(
            shown(line, End::Done),
            ["user", "Turn2", "question", "agent"]
        );
    }
    assert_eq!(
        shown("Allowed: rm", End::Done),
        ["user", "agent", "tool", "question", "agent"]
    );
    // The entries past a cut page are unknown, so the call stays.
    let cut = End::Cut {
        call: true,
        message: true,
    };
    assert_eq!(shown("Asked: Which one?", cut), ["user", "agent", "tool"]);

    for detail in [Detail::Full, Detail::Slim, Detail::Runs, Detail::Turns] {
        let cut = End::Cut {
            call: false,
            message: false,
        };
        for end in [End::Running, End::Done, cut] {
            let spans: u64 = project(&entries, end, detail).iter().map(span).sum();
            assert_eq!(spans, entries.len() as u64);
        }
    }
}

#[test]
fn tool_kinds_match_the_app() {
    #[derive(serde::Deserialize)]
    struct Case {
        text: String,
        name: Option<String>,
        #[serde(default)]
        asks: bool,
        kind: String,
    }

    let cases: Vec<Case> = serde_json::from_str(include_str!(
        "../../../../apps/desktop/tests/fixtures/tool-kinds.json"
    ))
    .unwrap();

    for case in cases {
        let title = Tool::read(&case.text).title;
        let asks = asks_user(case.name.as_deref(), &title, None);
        assert_eq!(asks, case.asks, "{:?}", case.text);
        assert_eq!(
            ToolKind::of(&case.text).to_string(),
            case.kind,
            "{:?}",
            case.text
        );
    }
}
