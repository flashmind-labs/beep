use super::*;
use crate::agents::Parts;
use beep_proto::node::agent::EntryKind;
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
    use beep_proto::node::agent::{Entry, Status};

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
