use super::*;
use crate::logs::claude::transcript::{self, Transcripts};
use crate::logs::window::{entry, of_call};
use beep_proto::node::agent::EntryKind;

/// A call's hash goes over the wire and is compared between a live session,
/// the agent's file and a later read, so it never changes. A file that keeps
/// only the hash of a call still lines up with a replay as before.
#[test]
fn a_call_is_named_by_the_hash_of_its_id() {
    assert_eq!(call_hash(""), 0);
    assert_eq!(call_hash("toolu_1"), 377_330_229);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    let line = serde_json::json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "ls"}}]}});
    std::fs::write(&path, format!("{line}\n")).unwrap();
    let page = transcript::entries(&path, 10, None, &Transcripts::new(1)).unwrap();
    let tool = page.excerpt.entries[0].tool.as_ref().unwrap();
    assert_eq!(tool.call, call_hash("toolu_1"));

    let said = |kind, text| entry(kind, text).unwrap();
    let file = [
        said(EntryKind::User, "Tidy the README"),
        of_call(said(EntryKind::Tool, "read: README.md"), "c1"),
        said(EntryKind::Agent, "It is tidy now"),
    ];
    let replay = [file[0].clone(), file[2].clone()];
    assert_eq!(
        file[1].tool.as_ref().map(|tool| tool.call),
        Some(call_hash("c1"))
    );
    assert_eq!(transcript::prefix_len(&file, &replay), Some(0));
}
