use super::*;
use std::path::Path;
#[cfg(unix)]
use {
    super::session::Command,
    crate::agents::Parts,
    beep_proto::SessionId,
    beep_proto::node::agent::{self, SessionsReply, Status},
    beep_proto::watched,
    std::{collections::BTreeMap, time::Duration},
};

/// A Claude Code session id, as its transcript file is named.
#[cfg(unix)]
const CLAUDE_ID: &str = "0f3c2a9e-1111-4222-8333-944455556666";

/// The shell helpers fake adapters share: `reply` answers the request
/// last read into `$line` with the id it carried.
pub(super) const REPLY: &str = r#"
log() { printf '%s\n' "$line" >> "$1"; }
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
handshake() {
    read -r line; log "$1"
    reply '{"protocolVersion":1,"agentCapabilities":{}}'
    read -r line; log "$1"
    reply '{"sessionId":"s"}'
}
system_handshake() {
    read -r line; log "$1"
    reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"systemPrompt":{}}}}'
    read -r line; log "$1"
    reply '{"sessionId":"s"}'
}
"#;

pub(super) fn script(name: &str, script: &str, log: &Path) -> AgentKind {
    AgentKind {
        name: name.into(),
        program: "sh".into(),
        args: vec![
            "-c".into(),
            format!("{REPLY}{script}"),
            "fake-adapter".into(),
            log.display().to_string(),
        ],
        env: Default::default(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    }
}

/// An agent that runs `script` in sh.
#[cfg(unix)]
fn sh_agent(name: &str, script: &str) -> AgentKind {
    AgentKind {
        name: name.into(),
        program: "sh".into(),
        args: vec!["-c".into(), format!("{REPLY}{script}")],
        env: BTreeMap::new(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    }
}

/// Agents that read Claude Code's sessions in `root`.
#[cfg(unix)]
fn agents_at(root: &std::path::Path) -> Agents {
    Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            crate::logs::claude::Store::at(root),
            Default::default(),
        ),
        ..Parts::default()
    })
}

/// An adapter whose one turn thinks in chunks, as Codex's reasoning
/// summaries arrive, then answers.
#[cfg(unix)]
const THINKING_ADAPTER: &str = r#"
update() { printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"%s","content":{"type":"text","text":"%s"}}}}\n' "$1" "$2"; }
read -r line
reply '{"protocolVersion":1,"agentCapabilities":{}}'
read -r line
reply '{"sessionId":"s"}'
while read -r line; do
case "$line" in
*session/prompt*)
  update agent_thought_chunk '\n\n'
  update agent_thought_chunk '**Checking 391**'
  update agent_thought_chunk '\n\nIt is 17 x'
  update agent_thought_chunk ' 23.'
  update agent_message_chunk 'Not prime.'
  reply '{"stopReason":"end_turn"}' ;;
*) reply '{}' ;;
esac
done
"#;

#[cfg(unix)]
#[tokio::test]
async fn a_transcript_read_gives_thoughts_only_to_a_server_that_asks() {
    let root = tempfile::tempdir().expect("a temp folder");
    let projects = root.path().join("claude/projects/-srv-project");
    std::fs::create_dir_all(&projects).expect("a projects folder");
    // A session started outside Beep, read from Claude Code's file.
    let lines = [
        serde_json::json!({"type": "user", "timestamp": "2026-10-29T08:00:00.000Z",
            "message": {"role": "user", "content": "is 391 prime?"}}),
        serde_json::json!({"type": "assistant", "timestamp": "2026-10-29T08:00:04.000Z",
            "message": {"content": [{"type": "thinking", "thinking": "Try 17.", "signature": "s"}]}}),
        serde_json::json!({"type": "assistant", "timestamp": "2026-10-29T08:00:05.000Z",
            "message": {"content": [{"type": "text", "text": "No."}]}}),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(projects.join(format!("{CLAUDE_ID}.jsonl")), text).expect("a transcript");
    let agents = agents_at(&root.path().join("claude"));
    let kinds = |reply: SessionsReply| -> Vec<(agent::EntryKind, String, Option<u64>)> {
        match reply {
            SessionsReply::Transcript { entries, .. } => entries
                .into_iter()
                .map(|entry| (entry.kind, entry.text, entry.ms))
                .collect(),
            other => panic!("not a transcript: {other:?}"),
        }
    };
    assert_eq!(
        kinds(
            transcript_reply(
                &agents.transcripts,
                &SessionId::from(CLAUDE_ID),
                10,
                true,
                None,
                agent::Detail::Full,
                0
            )
            .await
        ),
        [
            (agent::EntryKind::User, "is 391 prime?".into(), None),
            (agent::EntryKind::Thought, "Try 17.".into(), Some(4000)),
            (agent::EntryKind::Agent, "No.".into(), None),
        ]
    );
    assert_eq!(
        kinds(
            transcript_reply(
                &agents.transcripts,
                &SessionId::from(CLAUDE_ID),
                10,
                false,
                None,
                agent::Detail::Full,
                0
            )
            .await
        )
        .len(),
        2
    );

    // A reader whose rows moved asks for a call by its hash.
    let moved = "0f3c2a9e-1111-4222-8333-000000000002";
    let tool = |id: &str| {
        serde_json::json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": id, "name": "Bash", "input": {"command": id}}]}})
    };
    let said = |text: &str| serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}});
    let lines = [
        serde_json::json!({"type": "user", "message": {"role": "user", "content": "tidy"}}),
        said("Looking."),
        serde_json::json!({"type": "assistant", "message": {"content": [
            {"type": "thinking", "thinking": "Two calls.", "signature": "s"}]}}),
        tool("one"),
        tool("two"),
        said("Done."),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(projects.join(format!("{moved}.jsonl")), text).expect("a transcript");
    let asked_for = |call: &str, last, before, detail| {
        let call = crate::logs::tool_details::call_hash(call);
        let (transcripts, id) = (&agents.transcripts, SessionId::from(moved));
        async move {
            match transcript_reply(transcripts, &id, last, true, before, detail, call).await {
                SessionsReply::Transcript {
                    entries, earlier, ..
                } => {
                    // A call by its id, any other entry by its kind.
                    let shown: Vec<String> = entries
                        .iter()
                        .map(|entry| match &entry.tool {
                            Some(tool) => ["one", "two", "three"]
                                .into_iter()
                                .find(|id| crate::logs::tool_details::call_hash(id) == tool.call)
                                .unwrap_or("?")
                                .to_owned(),
                            None => format!("{:?}", entry.kind),
                        })
                        .collect();
                    (shown.join(" "), earlier)
                }
                other => panic!("not a transcript: {other:?}"),
            }
        }
    };
    // The row asked for holds the next call.
    assert_eq!(
        asked_for("one", 1, Some(5), agent::Detail::Full).await,
        ("one".into(), 4)
    );

    // Rows that really moved: a call now comes ahead of the others, and the
    // position read before holds the call ahead of the one asked for.
    let path = projects.join(format!("{moved}.jsonl"));
    let grown = std::fs::read_to_string(&path).expect("the transcript");
    let mut rows: Vec<String> = grown.lines().map(str::to_owned).collect();
    rows.insert(1, tool("zero").to_string());
    std::fs::write(&path, format!("{}\n", rows.join("\n"))).expect("a transcript");
    assert_eq!(
        asked_for("two", 1, Some(5), agent::Detail::Full).await,
        ("two".into(), 4)
    );

    // A call that is nowhere is found once the file has it.
    let (_, earlier) = asked_for("three", 1, Some(1), agent::Detail::Full).await;
    assert_eq!(earlier, 0);
    let mut file = std::fs::File::options()
        .append(true)
        .open(&path)
        .expect("a file");
    std::io::Write::write_all(&mut file, format!("{}\n", tool("three")).as_bytes())
        .expect("a line");
    assert_eq!(
        asked_for("three", 1, Some(1), agent::Detail::Full).await,
        ("three".into(), 0)
    );

    std::io::Write::write_all(&mut file, format!("{}\n", tool("four")).as_bytes()).expect("a line");

    // While a process runs a turn of it, its newest turn keeps its last call
    // out of a fold, as a follow shows it.
    let shape = |detail| {
        let (transcripts, id) = (&agents.transcripts, SessionId::from(moved));
        async move {
            match transcript_reply(transcripts, &id, 20, true, None, detail, 0).await {
                SessionsReply::Transcript { entries, .. } => entries
                    .last()
                    .is_some_and(|entry| entry.kind == agent::EntryKind::Tool),
                other => panic!("not a transcript: {other:?}"),
            }
        }
    };
    // A shell that waits on its input, named as Claude Code is.
    let mut process = tokio::process::Command::new("/bin/sh")
        .arg0("claude")
        .args(["-c", "read line"])
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("the process starts");
    let pid = process.id().expect("a pid");
    assert!(!shape(agent::Detail::Turns).await);
    let sessions = root.path().join("claude/sessions");
    std::fs::create_dir_all(&sessions).expect("a folder");
    std::fs::write(
        sessions.join(format!("{pid}.json")),
        serde_json::json!({ "pid": pid, "sessionId": moved, "status": "busy" }).to_string(),
    )
    .expect("a process file");
    // The process table is read at most once a second.
    tokio::time::timeout(Duration::from_secs(4), async {
        while !shape(agent::Detail::Turns).await {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("its newest turn shows as running");
    process.kill().await.expect("it stops");

    // A session this node runs, read from what it kept of the turn.
    let kind = sh_agent("codex", THINKING_ADAPTER);
    let begin = Begin {
        prompt: Some("is 391 prime?".into()),
        ..Begin::default()
    };
    let session = agents
        .starter
        .start(
            &kind,
            Some(root.path().to_str().expect("a UTF-8 path")),
            begin,
        )
        .await
        .expect("the session starts");
    let mut live = session.live.clone();
    tokio::time::timeout(
        Duration::from_secs(10),
        watched::wait_for(&mut live, |live| {
            live.status() == Status::Idle
                && live
                    .transcript(10)
                    .0
                    .iter()
                    .any(|entry| entry.text == "Not prime.")
        }),
    )
    .await
    .expect("the turn ends")
    .expect("the session is still there");
    let read = kinds(
        transcript_reply(
            &agents.transcripts,
            &session.id,
            10,
            true,
            None,
            agent::Detail::Full,
            0,
        )
        .await,
    );
    let shown: Vec<(agent::EntryKind, &str)> = read
        .iter()
        .map(|(kind, text, _)| (*kind, text.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (agent::EntryKind::User, "is 391 prime?"),
            (
                agent::EntryKind::Thought,
                "**Checking 391**\n\nIt is 17 x 23."
            ),
            (agent::EntryKind::Agent, "Not prime."),
        ]
    );
    assert!(read[1].2.is_some(), "a live thought says how long it took");
    let without = kinds(
        transcript_reply(
            &agents.transcripts,
            &session.id,
            10,
            false,
            None,
            agent::Detail::Full,
            0,
        )
        .await,
    );
    assert!(
        without
            .iter()
            .all(|(kind, _, _)| *kind != agent::EntryKind::Thought)
    );
    session.close().await;
}

#[cfg(unix)]
#[tokio::test]
async fn one_session_cannot_be_taken_over_twice() {
    // An adapter that never answers: the session stays starting.
    let kind = sh_agent("claude", "cat > /dev/null");
    let agents = Agents::new(Parts {
        kinds: vec![kind.clone()],
        ..Parts::default()
    });
    let id = "0f3c2a9e-1111-4222-8333-944455556666";
    let begin = || Begin {
        resume: Some(SessionId::from(id)),
        ..Begin::default()
    };
    let first = agents
        .starter
        .start(&kind, Some("/"), begin())
        .await
        .unwrap();
    let second = agents
        .starter
        .start(&kind, Some("/"), begin())
        .await
        .err()
        .unwrap();
    assert!(
        second
            .to_string()
            .contains(&format!("already runs here as {}", first.id)),
        "{second}"
    );
    assert_eq!(agents.sessions.owned().get(id), Some(&first.id));
}

#[cfg(unix)]
#[tokio::test]
async fn resumed_claude_reads_native_history_before_a_partial_replay() {
    use crate::logs::claude::transcript::replay_start;
    use crate::logs::window::of_call;
    use beep_proto::node::agent::{Entry, EntryKind};

    // A Codex, pi or flsh file keeps only the hash of a call, which gives
    // the replay nothing to line up on.
    let said = |kind, text: &str| Entry::new(kind, text.into());
    let file = [
        said(EntryKind::User, "Tidy the README"),
        of_call(said(EntryKind::Tool, "read: README.md"), "c1"),
        said(EntryKind::Agent, "It is tidy now"),
    ];
    let replay = [file[0].clone(), file[2].clone()];
    let start = replay_start(&file, &replay);
    assert_eq!((start.at, start.guessed), (0, false));

    // A long brief is cut to fit the file's entries, and replayed whole.
    let prompt = format!(
        "{}\nTidy the README",
        crate::tags::context(&"brief ".repeat(1000))
    );
    let cut = crate::tags::cut_prompt(&prompt, crate::logs::window::MAX_ENTRY);
    let long = [
        said(EntryKind::User, &cut),
        file[1].clone(),
        file[2].clone(),
    ];
    let replay = [said(EntryKind::User, &prompt), file[2].clone()];
    let start = replay_start(&long, &replay);
    assert_eq!((start.at, start.guessed), (0, false));

    for compacted in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("claude");
        let folder = config.join("projects/project");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("{CLAUDE_ID}.jsonl"));
        let mut records = vec![
            serde_json::json!({"type":"user", "uuid":"old-user", "message":{"content":"yes"}}),
            serde_json::json!({"type":"assistant", "uuid":"old-agent", "parentUuid":"old-user", "message":{"content":[{"type":"text", "text":"Original answer"}]}}),
        ];
        let summary = "This session is being continued from a previous conversation that ran out of context. Keep the literal <beep-context>example</beep-context> in the summary.";
        if compacted {
            records.push(serde_json::json!({"type":"system", "subtype":"compact_boundary"}));
            records.push(serde_json::json!({"type":"user","isCompactSummary":true,"message":{"content":"Older summary"}}));
            records.push(serde_json::json!({"type":"assistant","message":{"content":[{"type":"text","text":"Intermediate reply"}]}}));
            records.push(serde_json::json!({"type":"system", "subtype":"compact_boundary"}));
        }
        records.extend([
            serde_json::json!({"type":"user", "uuid":"new-user", "parentUuid":"missing", "isCompactSummary":compacted, "message":{"content":if compacted {summary} else {"yes"}}}),
            serde_json::json!({"type":"assistant", "uuid":"new-agent", "parentUuid":"new-user", "message":{"content":[{"type":"text", "text":"Recent answer"}]}}),
        ]);
        let text = records
            .iter()
            .map(|record| format!("{record}\n"))
            .collect::<String>();
        std::fs::write(&path, &text).unwrap();
        let agents = agents_at(&config);
        let script = r#"
update() { printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"%s","content":{"type":"text","text":"%s"}}}}\n' "$1" "$2"; }
read -r line
reply '{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}'
read -r line
update user_message_chunk yes
update agent_message_chunk 'Recent answer'
read -r _ < GATE
reply '{}'
while read -r line; do
  case "$line" in
    *session/prompt*) update agent_message_chunk 'New answer'; reply '{"stopReason":"end_turn"}' ;;
    *) reply '{}' ;;
  esac
done
"#;
        let script = if compacted {
            script.replace("update user_message_chunk yes", &format!("update user_message_chunk '<beep-context>Context</beep-context>'\nupdate user_message_chunk '{summary}'"))
        } else {
            script.to_owned()
        };
        // Holds the load until the test writes to it.
        let gate = root.path().join("gate");
        let made = std::process::Command::new("mkfifo").arg(&gate).status();
        assert!(made.unwrap().success());
        let script = script.replace("GATE", &format!("'{}'", gate.display()));
        let session = agents
            .starter
            .start(
                &sh_agent("claude", &script),
                Some(root.path().to_str().unwrap()),
                Begin {
                    resume: Some(CLAUDE_ID.into()),
                    ..Begin::default()
                },
            )
            .await
            .unwrap();
        // While the agent still loads, a reader gets the entries it asks for
        // from the file, not only those replayed so far.
        let mut live = session.live.clone();
        tokio::time::timeout(
            Duration::from_secs(10),
            watched::wait_for(&mut live, |live| live.retained_range().1 == 2),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(session.info().state.status, Status::Starting);
        let end = if compacted { 4 } else { 2 };
        let loading = agents
            .transcripts
            .live_transcript(&session, 1, Some(end))
            .await;
        assert_eq!((loading.earlier, loading.entries.len()), (end - 1, 1));
        let loading = agents.transcripts.live_transcript(&session, 20, None).await;
        assert_eq!((loading.earlier, loading.at_start), (0, true));
        assert_eq!(loading.entries.len() as u64, end + 2);
        tokio::fs::write(&gate, "go\n").await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(10),
            watched::wait_for(&mut live, |live| live.status() == Status::Idle),
        )
        .await
        .unwrap()
        .unwrap();

        let expected = if compacted {
            super::compaction::summary_note(summary)
        } else {
            "yes".to_owned()
        };
        let recent_page = agents.transcripts.live_transcript(&session, 2, None).await;
        let (recent, earlier) = (recent_page.entries, recent_page.earlier);
        assert_eq!(
            recent
                .iter()
                .map(|entry| entry.text.as_str())
                .collect::<Vec<_>>(),
            [expected.as_str(), "Recent answer"]
        );
        assert_eq!(earlier, if compacted { 4 } else { 2 });
        let older_page = agents
            .transcripts
            .live_transcript(&session, 20, Some(earlier))
            .await;
        let (older, start) = (older_page.entries, older_page.earlier);
        assert_eq!(start, 0);
        assert!(older_page.at_start);
        assert_eq!(older[0].text, "yes");
        assert_eq!(older[1].text, "Original answer");
        assert_eq!(older.len(), earlier as usize);
        if compacted {
            assert_eq!(older[2].kind, EntryKind::Compacted);
            assert_eq!(older[2].text, "[conversation compacted]\nOlder summary");
            assert_eq!(older[3].text, "Intermediate reply");
            assert_eq!(recent[0].kind, EntryKind::Compacted);
        }
        let joined_page = agents.transcripts.live_transcript(&session, 20, None).await;
        let (joined, start) = (joined_page.entries, joined_page.earlier);
        assert_eq!(start, 0);
        assert!(joined_page.at_start);
        assert_eq!(joined.len(), older.len() + recent.len());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text,
            "native history stays intact"
        );

        session
            .order(Command::Prompt("Continue".to_owned().into()))
            .await
            .unwrap();
        tokio::time::timeout(
            Duration::from_secs(10),
            watched::wait_for(&mut live, |live| live.info.turns == 1),
        )
        .await
        .unwrap()
        .unwrap();
        let updated_page = agents.transcripts.live_transcript(&session, 20, None).await;
        let (updated, start) = (updated_page.entries, updated_page.earlier);
        assert_eq!(start, 0);
        assert!(updated_page.at_start);
        assert_eq!(&updated[..joined.len()], joined);
        assert_eq!(updated.last().unwrap().text, "New answer");
        session.close().await;
    }
}
