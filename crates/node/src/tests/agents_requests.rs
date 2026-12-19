use super::*;
use crate::agents::Parts;
use beep_proto::node::agent::{Entry, EntryKind};
use serde_json::json;
use std::{fs, path::Path};

const CODEX_ID: &str = "01a199e3-03f2-7820-a29e-067ae8c4ec85";
const PI_ID: &str = "pi-session-1";

fn lines(values: &[serde_json::Value]) -> String {
    values.iter().map(|line| format!("{line}\n")).collect()
}

/// A fabricated Codex rollout: a prompt, reasoning, a call and its
/// output, an answer, then a second prompt and answer.
fn codex_rollout() -> String {
    let user = |text: &str| json!({"type": "event_msg", "payload": {"type": "user_message", "message": text}});
    let said = |text: &str| {
        json!({"type": "response_item", "payload": {"type": "message",
        "role": "assistant", "content": [{"type": "output_text", "text": text}]}})
    };
    lines(&[
        json!({"type": "session_meta", "payload": {"id": CODEX_ID, "cwd": "/srv/project",
            "timestamp": "2026-11-02T01:32:34.000Z", "source": "cli"}}),
        json!({"type": "response_item", "payload": {"type": "message", "role": "user",
            "content": [{"type": "input_text", "text": "<environment_context>"}]}}),
        user("fix the retry flag"),
        json!({"type": "response_item", "payload": {"type": "reasoning",
            "summary": [{"type": "summary_text", "text": "Looking at the flag"}]}}),
        json!({"type": "response_item", "payload": {"type": "function_call", "name": "exec_command",
            "arguments": "{\"cmd\":\"cargo test\"}", "call_id": "c1"}}),
        json!({"type": "response_item", "payload": {"type": "function_call_output", "call_id": "c1", "output": "ok"}}),
        said("The flag is fixed."),
        user("now the docs"),
        said("Docs updated."),
    ])
}

fn pi_session() -> String {
    lines(&[
        json!({"type": "session", "id": PI_ID, "cwd": "/srv/project", "timestamp": "2026-11-02T01:32:34.000Z"}),
        json!({"type": "message", "message": {"role": "user", "content": [{"type": "text", "text": "list the files"}]}}),
        json!({"type": "message", "message": {"role": "assistant", "content": [
            {"type": "thinking", "thinking": "I will run ls"},
            {"type": "toolCall", "id": "t1", "name": "bash", "arguments": {"command": "ls"}},
            {"type": "text", "text": "Here they are."}]}}),
        json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "t1", "isError": true,
            "content": [{"type": "text", "text": "boom"}]}}),
    ])
}

fn agents(codex: &Path, pi: &Path) -> Agents {
    let nothing = tempfile::tempdir().expect("a temp folder");
    Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            crate::logs::claude::Store::at(nothing.path()),
            crate::logs::found::Stores::at(Some(codex), Some(pi), None),
        ),
        ..Parts::default()
    })
}

async fn read(agents: &Agents, id: &str, last: u32) -> SessionsReply {
    transcript_reply(&agents.transcripts, &SessionId::from(id), last, true, None).await
}

#[tokio::test]
async fn checking_running_sessions_scans_the_store_once_per_listing() {
    let codex = tempfile::tempdir().unwrap();
    let pi = tempfile::tempdir().unwrap();
    let dir = codex.path().join("sessions/2026/11/02");
    fs::create_dir_all(&dir).unwrap();
    let agents = agents(codex.path(), pi.path());
    let scans = &agents.listings.stores().scans;

    for pass in 1..=2 {
        for index in 0..10 {
            let id = format!("session-{pass}-{index}");
            fs::write(
                dir.join(format!("rollout-{id}.jsonl")),
                codex_rollout().replace(CODEX_ID, &id),
            )
            .unwrap();
        }

        let listed = agents
            .listings
            .stores_external("codex", 20, None)
            .await
            .unwrap();
        assert_eq!(listed.len(), pass * 10);
        assert_eq!(scans.load(std::sync::atomic::Ordering::Relaxed), pass);
    }
}

#[tokio::test]
async fn a_codex_session_started_outside_beep_lists_then_reads() {
    let codex = tempfile::tempdir().expect("a temp folder");
    let pi = tempfile::tempdir().expect("a temp folder");
    let dir = codex.path().join("sessions/2026/11/02");
    fs::create_dir_all(&dir).expect("folders");
    fs::write(
        dir.join(format!("rollout-2026-11-02T02-32-34-{CODEX_ID}.jsonl")),
        codex_rollout(),
    )
    .expect("a rollout");
    let agents = agents(codex.path(), pi.path());

    let listed = agents
        .listings
        .stores_external("codex", 10, Some(CODEX_ID.into()))
        .await
        .expect("the listing");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, CODEX_ID);
    assert_eq!(listed[0].agent, "codex");

    let SessionsReply::Transcript {
        entries,
        earlier,
        at_start,
    } = read(&agents, CODEX_ID, 50).await
    else {
        panic!("a transcript");
    };
    let shown: Vec<(EntryKind, &str)> = entries
        .iter()
        .map(|entry| (entry.kind, entry.text.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (EntryKind::User, "fix the retry flag"),
            (EntryKind::Thought, "Looking at the flag"),
            (EntryKind::Tool, "exec_command: cargo test"),
            (EntryKind::Agent, "The flag is fixed."),
            (EntryKind::User, "now the docs"),
            (EntryKind::Agent, "Docs updated."),
        ]
    );
    assert_eq!(earlier, 0);
    assert!(at_start);

    let SessionsReply::Transcript {
        entries,
        earlier,
        at_start,
    } = read(&agents, CODEX_ID, 2).await
    else {
        panic!("a transcript");
    };
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].text, "Docs updated.");
    assert_eq!(earlier, 4);
    assert!(!at_start);
}

#[tokio::test]
async fn pages_before_an_entry_cover_a_found_session_without_a_gap_or_a_repeat() {
    let codex = tempfile::tempdir().expect("a temp folder");
    let pi = tempfile::tempdir().expect("a temp folder");
    let dir = codex.path().join("sessions/2026/11/02");
    fs::create_dir_all(&dir).expect("folders");
    fs::write(
        dir.join(format!("rollout-2026-11-02T02-32-34-{CODEX_ID}.jsonl")),
        codex_rollout(),
    )
    .expect("a rollout");
    let agents = agents(codex.path(), pi.path());
    let SessionsReply::Transcript { entries: all, .. } = read(&agents, CODEX_ID, 50).await else {
        panic!("a transcript");
    };

    let mut seen = Vec::new();
    let mut before = None;

    loop {
        let SessionsReply::Transcript {
            entries, earlier, ..
        } = transcript_reply(
            &agents.transcripts,
            &SessionId::from(CODEX_ID),
            4,
            true,
            before,
        )
        .await
        else {
            panic!("a transcript");
        };

        if let Some(end) = before {
            assert_eq!(
                u64::from(earlier) + entries.len() as u64,
                end,
                "ends at before"
            );
        }

        if entries.is_empty() {
            break;
        }

        seen.splice(0..0, entries);
        before = Some(u64::from(earlier));

        if earlier == 0 {
            break;
        }
    }

    assert_eq!(seen, all);
}

#[tokio::test]
async fn a_pi_session_reads_and_marks_a_failed_call() {
    let codex = tempfile::tempdir().expect("a temp folder");
    let pi = tempfile::tempdir().expect("a temp folder");
    let dir = pi.path().join("--srv-project--");
    fs::create_dir_all(&dir).expect("folders");
    fs::write(
        dir.join(format!("2026-11-02T01-32-34-000Z_{PI_ID}.jsonl")),
        pi_session(),
    )
    .expect("a session");
    let agents = agents(codex.path(), pi.path());
    let SessionsReply::Transcript { entries, .. } = read(&agents, PI_ID, 50).await else {
        panic!("a transcript");
    };
    let shown: Vec<(EntryKind, &str)> = entries
        .iter()
        .map(|entry| (entry.kind, entry.text.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (EntryKind::User, "list the files"),
            (EntryKind::Thought, "I will run ls"),
            (EntryKind::Tool, "bash: ls (failed)"),
            (EntryKind::Agent, "Here they are."),
        ]
    );
}

#[tokio::test]
async fn a_native_codex_conversation_reads_only_its_own_messages_and_outputs() {
    let codex = tempfile::tempdir().expect("a temp folder");
    let pi = tempfile::tempdir().expect("a temp folder");
    let dir = codex.path().join("sessions/2026/11/02");
    fs::create_dir_all(&dir).expect("folders");
    let text = lines(&[
        json!({"type":"session_meta","payload":{"id":CODEX_ID,"cwd":"/srv/project","source":{"subagent":{}},"agent_path":"/root/check","subagent_history_start_ordinal":3}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"Parent history"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"text":"Parent answer"}]}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"Check the fixture"}}),
        json!({"type":"event_msg","payload":{"type":"task_started"}}),
        json!({"type":"response_item","payload":{"type":"function_call","name":"exec_command","arguments":"{\"cmd\":\"cargo test\"}","call_id":"c1"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"1 test passed"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"text":"The fixture passes."}]}}),
        json!({"type":"event_msg","payload":{"type":"task_complete"}}),
    ]);
    fs::write(dir.join(format!("rollout-example-{CODEX_ID}.jsonl")), text).expect("rollout");
    let agents = agents(codex.path(), pi.path());
    let id = format!("subagent:codex:{CODEX_ID}");
    let listed = agents
        .listings
        .stores_external("codex", 10, None)
        .await
        .expect("roots");
    assert!(listed.is_empty());
    let listed = agents
        .listings
        .stores_external("codex", 1, Some(SessionId::from(id.clone())))
        .await
        .expect("native session");
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].presence,
        beep_proto::node::agent::Presence::Stopped
    );
    let SessionsReply::Transcript {
        entries, earlier, ..
    } = read(&agents, &id, 50).await
    else {
        panic!("transcript")
    };
    assert_eq!(earlier, 0);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].text, "Check the fixture");
    assert_eq!(
        entries[1].text,
        "exec_command: cargo test [completed]\n1 test passed"
    );
    assert_eq!(entries[2].text, "The fixture passes.");
    let SessionsReply::Transcript {
        entries: tail,
        earlier,
        ..
    } = read(&agents, &id, 1).await
    else {
        panic!("last entry")
    };
    assert_eq!(earlier, 2);
    assert_eq!(tail, entries[2..]);
    let SessionsReply::Transcript {
        entries: first,
        earlier,
        at_start,
    } = transcript_reply(&agents.transcripts, &SessionId::from(&id), 2, true, Some(2)).await
    else {
        panic!("older entries")
    };
    assert_eq!(earlier, 0);
    assert!(at_start);
    assert_eq!(first, entries[..2]);
}

#[tokio::test]
async fn a_folder_listing_shows_an_edit_made_after_the_status_was_kept() {
    use crate::agents::checkout::tests::{has_git, repo};
    use std::time::Duration;

    if !has_git() {
        return;
    }

    let (_dir, work) = repo("folder");
    let agents = Agents::new(Parts {
        folders: vec![work.clone()],
        ..Parts::default()
    });
    let root = work.to_str().unwrap();
    let readme = |reply: SessionsReply| match reply {
        SessionsReply::Folder { folder } => {
            folder
                .entries
                .iter()
                .find(|e| e.name == "README.md")
                .unwrap()
                .change
        }
        other => panic!("not a folder: {other:?}"),
    };

    // Listed until the checkout's watch holds and keeps the status.
    for _ in 0..3 {
        let reply = folder_reply(&agents, root, String::new(), false, 0).await;
        assert_eq!(readme(reply), None);
    }

    fs::write(work.join("README.md"), "hi\nthere\n").unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let reply = folder_reply(&agents, root, String::new(), false, 0).await;

            if readme(reply).is_some() {
                return;
            }

            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the edit shows");
}

#[cfg(unix)]
#[tokio::test]
async fn an_upload_does_not_write_through_a_link_at_its_part_path() {
    let dir = tempfile::TempDir::new().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let target = root.join("precious.txt");
    fs::write(&target, b"keep").unwrap();
    let part = work_folder::begin(&work_folder::WorkRoot::at(&root).unwrap(), "pic.png").unwrap();
    std::os::unix::fs::symlink(&target, &part.part).unwrap();
    let landing = Landing::Folder { root, part };

    assert!(landing.create().await.is_err());
    assert_eq!(fs::read(&target).unwrap(), b"keep");
}

#[tokio::test]
async fn a_shifted_history_page_marks_at_start_when_reaching_entry_zero() {
    use crate::agents::session::{History, Source};

    let codex = tempfile::tempdir().expect("a temp folder");
    let pi = tempfile::tempdir().expect("a temp folder");
    let dir = codex.path().join("sessions/2026/11/02");
    fs::create_dir_all(&dir).expect("folders");
    fs::write(
        dir.join(format!("rollout-2026-11-02T02-32-34-{CODEX_ID}.jsonl")),
        codex_rollout(),
    )
    .expect("a rollout");
    let agents = agents(codex.path(), pi.path());

    // 6 entries on disk, live numbering shifted ahead by 10 (client 16 -> file 6).
    let history = History {
        session: SessionId::from(CODEX_ID),
        source: Source::Stores(SessionId::from(CODEX_ID)),
        native: 16,
        dropped: 16,
        shift: 10,
        guessed: false,
    };

    // First page before 16 (file 6), limit 2 -> file[4..6], not yet at entry 0.
    let mid = agents
        .listings
        .history_page(history.clone(), 2, 16)
        .await
        .expect("mid page");
    assert_eq!(mid.entries.len(), 2);
    assert_eq!(mid.earlier, 14);
    assert!(!mid.at_start);

    // Remaining page before 14 (file 4), limit 10 -> file[0..4], shifted earlier=10, at_start=true.
    let first = agents
        .listings
        .history_page(history.clone(), 10, 14)
        .await
        .expect("first page");
    assert_eq!(first.entries.len(), 4);
    assert_eq!(first.earlier, 10);
    assert!(first.at_start);
    assert_eq!(first.entries[0].text, "fix the retry flag");

    // Asking at the shifted start (10 -> file 0) returns empty with at_start=true.
    let empty = agents
        .listings
        .history_page(history, 10, 10)
        .await
        .expect("empty at start");
    assert!(empty.entries.is_empty());
    assert_eq!(empty.earlier, 10);
    assert!(empty.at_start);
}

#[tokio::test]
async fn newest_page_and_boundary_crossing_realign_drifted_history() {
    use crate::agents::{
        live::Live,
        session::{History, Lined, Session, Source},
    };
    use beep_proto::node::agent::Status;

    let codex = tempfile::tempdir().expect("a temp folder");
    let pi = tempfile::tempdir().expect("a temp folder");
    let dir = codex.path().join("sessions/2026/11/02");
    fs::create_dir_all(&dir).expect("folders");
    fs::write(
        dir.join(format!("rollout-2026-11-02T02-32-34-{CODEX_ID}.jsonl")),
        codex_rollout(),
    )
    .expect("a rollout");
    let agents = agents(codex.path(), pi.path());

    // 6 entries on disk. History was lined up earlier at (native=2, dropped=2),
    // then 10 more live entries dropped (more than disk wrote) leaving only the
    // last 2 entries in the live tail. Without realigning, edge = 2 + 10 = 12
    // is past the 6-entry file and would prepend the file's tail again.
    let make_session = || {
        let mut live = Live::default();
        live.info.agent = "codex".into();
        live.info.id = SessionId::from(CODEX_ID);
        live.info.state.status = Status::Idle;
        live.agent_session = Some(SessionId::from(CODEX_ID));
        live.set_tail_for_test(
            12,
            vec![
                Entry::new(EntryKind::User, "now the docs".into()),
                Entry::new(EntryKind::Agent, "Docs updated.".into()),
            ],
        );
        let stale = Lined::Found(History {
            session: SessionId::from(CODEX_ID),
            source: Source::Stores(SessionId::from(CODEX_ID)),
            native: 2,
            dropped: 2,
            shift: 0,
            guessed: false,
        });
        Session::for_transcript_test("codex", SessionId::from(CODEX_ID), live, Some(stale))
    };

    // Reading the newest page (before = None) with kept (2) < last (10) realigns
    // and returns all 6 entries once, keeping client numbering at 12..14 for the tail.
    let session = make_session();
    let newest = agents.transcripts.live_transcript(&session, 10, None).await;
    let shown: Vec<(EntryKind, &str)> = newest
        .entries
        .iter()
        .map(|entry| (entry.kind, entry.text.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (EntryKind::User, "fix the retry flag"),
            (EntryKind::Thought, "Looking at the flag"),
            (EntryKind::Tool, "exec_command: cargo test"),
            (EntryKind::Agent, "The flag is fixed."),
            (EntryKind::User, "now the docs"),
            (EntryKind::Agent, "Docs updated."),
        ]
    );
    assert!(newest.at_start);
    assert_eq!(newest.earlier, 8);

    // Reading a page with before > edge (13 > 12) whose window crosses edge
    // (13 - 4 = 9 < 12) also realigns instead of duplicating the tail.
    let crossing_session = make_session();
    let crossing = agents
        .transcripts
        .live_transcript(&crossing_session, 4, Some(13))
        .await;
    let shown: Vec<(EntryKind, &str)> = crossing
        .entries
        .iter()
        .map(|entry| (entry.kind, entry.text.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            (EntryKind::Thought, "Looking at the flag"),
            (EntryKind::Tool, "exec_command: cargo test"),
            (EntryKind::Agent, "The flag is fixed."),
            (EntryKind::User, "now the docs"),
        ]
    );
    assert_eq!(crossing.earlier, 9);
    assert!(!crossing.at_start);
}

const AGY_ID: &str = "7d2e9c40-5b1a-4f3e-9a6c-0d8e2f1b3c4a";

/// A step of a fabricated Antigravity conversation.
enum AgyStep {
    User(&'static str),
    /// The model's thinking, its reply and the commands it ran.
    Reply(&'static str, &'static str, &'static [&'static str]),
    Compacted,
}

/// A long tool-heavy Antigravity conversation: six prompts, two
/// compactions, and a turn of many commands between the fourth prompt and
/// its reply.
const AGY_STEPS: &[AgyStep] = &[
    AgyStep::User("set up the parity check"),
    AgyStep::Reply("Reading the repo layout", "", &["ls -la /srv/project"]),
    AgyStep::Reply("", "Two crates: node and wire.", &[]),
    AgyStep::User("why is the build slow?"),
    AgyStep::Reply(
        "Checking the build graph",
        "",
        &["cargo build --timings", "cat target/timings.html"],
    ),
    AgyStep::Reply("", "The proc macro crate takes 40 s.", &[]),
    AgyStep::Compacted,
    AgyStep::User("where do i set the peer list? which file"),
    AgyStep::Reply(
        "The config lives next to the binary",
        "",
        &["cat /srv/project/deploy/node.toml"],
    ),
    AgyStep::Reply(
        "",
        "On the build box: deploy/node.toml, reloaded without a restart.",
        &[],
    ),
    AgyStep::User("and will that remove the delay? did you check the binary?"),
    AgyStep::Reply(
        "Reading the config loader first",
        "",
        &[
            "objdump -d --start-address=0x100 node",
            "objdump -d --start-address=0x200 node",
        ],
    ),
    AgyStep::Reply(
        "The loader never reads a delay",
        "",
        &["python3 scan.py 0x300"],
    ),
    AgyStep::Compacted,
    AgyStep::Reply(
        "Scan again after compaction",
        "",
        &[
            "objdump -R node",
            "python3 scan.py 0x400",
            "objdump -d --start-address=0x500 node",
            "objdump -d --start-address=0x600 node",
        ],
    ),
    AgyStep::Reply(
        "The delay sits in the broadcast loop",
        "",
        &["objdump -d --start-address=0x700 node"],
    ),
    AgyStep::Reply(
        "Confirmed by the timer table",
        "No. The peer list only lifts the peer cap; the delay is a fixed 30 ms in the broadcast loop.",
        &[],
    ),
    AgyStep::User("which addresses does it compare against?"),
    AgyStep::Reply(
        "Looking for the address table",
        "",
        &[
            "objdump -d --start-address=0x800 node",
            "python3 scan.py addresses",
        ],
    ),
    AgyStep::Reply(
        "",
        "Four 20-byte addresses at 0x900; no IPs in the binary.",
        &[],
    ),
    AgyStep::User("write that down in the docs"),
    AgyStep::Reply("Drafting the note", "", &["tee docs/delay.md"]),
    AgyStep::Reply("", "Done: documented in docs/delay.md.", &[]),
];

/// Writes `AGY_STEPS` as the conversation `AGY_ID` in `conversations`, and
/// returns its entries as the node reads them from the database.
fn agy_conversation(conversations: &Path) -> Vec<Entry> {
    use crate::logs::found::agy::{
        Call, Reply, ReplyStep, Trajectory, UserInput, UserStep, Workspace,
    };
    use crate::logs::window::COMPACTED_ENTRY;
    use prost::Message;
    use rusqlite::Connection;

    let conn = Connection::open(conversations.join(format!("{AGY_ID}.db"))).expect("a database");
    conn.execute_batch(
        "CREATE TABLE steps (idx INTEGER PRIMARY KEY, step_type INTEGER, status INTEGER, step_payload BLOB);
         CREATE TABLE trajectory_metadata_blob (id TEXT DEFAULT 'main' PRIMARY KEY, data BLOB);",
    )
    .expect("the schema");
    let trajectory = Trajectory {
        workspaces: vec![Workspace {
            uri: "file:///srv/project".to_owned(),
        }],
        created: None,
    };
    conn.execute(
        "INSERT INTO trajectory_metadata_blob (data) VALUES (?1)",
        [trajectory.encode_to_vec()],
    )
    .expect("the trajectory");

    let mut entries = Vec::new();
    let mut calls = 0;
    for (idx, step) in (0_i64..).zip(AGY_STEPS) {
        let (kind, payload) = match step {
            AgyStep::User(text) => {
                entries.push(Entry::new(EntryKind::User, (*text).to_owned()));
                let step = UserStep {
                    user: Some(UserInput {
                        text: (*text).to_owned(),
                    }),
                };
                (14, step.encode_to_vec())
            }
            AgyStep::Reply(thinking, text, commands) => {
                if !thinking.is_empty() {
                    entries.push(Entry::new(EntryKind::Thought, (*thinking).to_owned()));
                }
                if !text.is_empty() {
                    entries.push(Entry::new(EntryKind::Agent, (*text).to_owned()));
                }
                let made: Vec<Call> = commands
                    .iter()
                    .map(|command| {
                        calls += 1;
                        entries.push(Entry::new(
                            EntryKind::Tool,
                            format!("run_command: {command}"),
                        ));
                        Call {
                            id: format!("c{calls}"),
                            name: "run_command".into(),
                            args: json!({ "CommandLine": command }).to_string(),
                        }
                    })
                    .collect();
                let step = ReplyStep {
                    reply: Some(Reply {
                        text: (*text).to_owned(),
                        thinking: (*thinking).to_owned(),
                        calls: made,
                    }),
                };
                (15, step.encode_to_vec())
            }
            AgyStep::Compacted => {
                entries.push(Entry::new(EntryKind::Compacted, COMPACTED_ENTRY.to_owned()));
                (23, Vec::new())
            }
        };
        conn.execute(
            "INSERT INTO steps VALUES (?1, ?2, 3, ?3)",
            rusqlite::params![idx, kind, payload],
        )
        .expect("a step");
    }

    entries
}

/// The live tail of an Antigravity session over the native entries
/// `history`: tool entries carry their call and output as ACP gave them,
/// where the database keeps only a title, and a note the database lacks ends
/// it.
fn agy_live_tail(history: &[Entry]) -> Vec<Entry> {
    let mut tail: Vec<Entry> = history
        .iter()
        .map(|entry| match entry.kind {
            EntryKind::Tool => {
                let command = entry.text.strip_prefix("run_command: ").expect("a command");
                let mut live = Entry::new(
                    EntryKind::Tool,
                    format!("{command} [completed]\nCommand exited with code 0."),
                );
                live.tool = Some(beep_proto::AgentToolCall {
                    name: Some("run_command".into()),
                    input: Some(json!({ "CommandLine": command }).to_string()),
                    ..Default::default()
                });
                live
            }
            _ => entry.clone(),
        })
        .collect();
    tail.push(Entry::new(EntryKind::Other, "(made docs/delay.md)".into()));
    tail
}

fn shown(entries: &[Entry]) -> Vec<(EntryKind, String)> {
    entries
        .iter()
        .map(|entry| {
            (
                entry.kind,
                entry.text.lines().next().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

/// Every page of `session`'s transcript, read as the desktop reads them:
/// the newest `last`, then `last` before each page's `earlier` until the
/// start, each page ending where it was asked to.
async fn paged(agents: &Agents, session: &crate::agents::Session, last: usize) -> Vec<Entry> {
    let mut seen = Vec::new();
    let mut before = None;

    loop {
        let page = agents
            .transcripts
            .live_transcript(session, last, before)
            .await;
        if let Some(end) = before {
            assert_eq!(
                page.earlier + page.entries.len() as u64,
                end,
                "a page ends at before: {:?}",
                shown(&page.entries)
            );
        }
        assert!(!page.entries.is_empty(), "an empty page before {before:?}");

        seen.splice(0..0, page.entries);
        if page.at_start {
            break;
        }
        before = Some(page.earlier);
    }

    seen
}

#[tokio::test]
async fn paging_an_agy_session_keeps_pages_contiguous_after_realigning() {
    use crate::agents::{
        live::Live,
        session::{History, Lined, Session, Source},
    };
    use beep_proto::node::agent::Status;

    let dir = tempfile::tempdir().expect("a temp folder");
    let conversations = dir.path().join("conversations");
    fs::create_dir_all(&conversations).expect("folders");
    let native = agy_conversation(&conversations);
    let agents = Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            crate::logs::claude::Store::at(dir.path()),
            crate::logs::found::Stores::default().with_agy(&conversations),
        ),
        ..Parts::default()
    });

    // The live tail begins inside the tool-heavy turn, three commands before
    // its next thought, after the ring buffer dropped 300 entries.
    let first = native
        .iter()
        .position(|entry| entry.text == "run_command: python3 scan.py 0x400")
        .expect("the tail's first entry");
    let tail = agy_live_tail(&native[first..]);
    let dropped = 300;
    let mut expected = native[..first].to_vec();
    expected.extend(tail.iter().cloned());
    let session = |history: Option<Lined>| {
        let mut live = Live::default();
        live.info.agent = "agy".into();
        live.info.id = SessionId::from(AGY_ID);
        live.info.state.status = Status::Idle;
        live.agent_session = Some(SessionId::from(AGY_ID));
        live.set_tail_for_test(dropped, tail.clone());
        Session::for_transcript_test("agy", SessionId::from(AGY_ID), live, history)
    };

    // Lined up fresh.
    for last in [7, 40] {
        let seen = paged(&agents, &session(None), last).await;
        assert_eq!(shown(&seen), shown(&expected), "pages of {last}");
    }

    // Lined up earlier, when the tail began 20 entries before: the tail has
    // dropped those since, and two native entries it never had, so the
    // history's edge drifted two entries early. Lined up again, the clients'
    // numbers keep matching the file, so the session's start stays reachable:
    // the two file entries just before the tail have no number and stay out,
    // and no page repeats or skips an entry.
    let gone = 20;
    let stale = Lined::Found(History {
        session: SessionId::from(AGY_ID),
        source: Source::Stores(SessionId::from(AGY_ID)),
        native: first as u64 - gone - 2,
        dropped: dropped - gone,
        shift: 0,
        guessed: false,
    });
    for last in [7, 40] {
        let seen = paged(&agents, &session(Some(stale.clone())), last).await;
        let mut kept = native[..first - 2].to_vec();
        kept.extend(tail.iter().cloned());
        assert_eq!(shown(&seen), shown(&kept), "stale pages of {last}");
    }
}
