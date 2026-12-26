use super::{select_transcript_entries, settled_after_turn, summary_from_view};
use crate::types::AgentView;
use beep_proto::node::agent::{Entry, EntryKind, Status};
use iroh::SecretKey;

fn wire_entry(kind: EntryKind, text: &str) -> Entry {
    Entry::new(kind, text.to_owned())
}

#[test]
fn settled_after_turn_blocks_stale_idle_until_new_turn_or_working_transition() {
    assert!(settled_after_turn(Status::Idle, 4, None, false));
    assert!(!settled_after_turn(Status::Idle, 4, Some(4), false));
    assert!(settled_after_turn(Status::Idle, 5, Some(4), false));
    assert!(settled_after_turn(Status::Idle, 4, Some(4), true));
    assert!(settled_after_turn(Status::Asking, 4, Some(4), false));
    assert!(settled_after_turn(Status::Ended, 4, Some(4), false));
}

#[test]
fn select_transcript_entries_filters_assistant_only_and_keeps_newest_order() {
    let entries = vec![
        wire_entry(EntryKind::User, "first prompt"),
        wire_entry(EntryKind::Agent, "first answer"),
        wire_entry(EntryKind::Tool, "tool output 1"),
        wire_entry(EntryKind::Agent, "second answer"),
        wire_entry(EntryKind::User, "follow up"),
        wire_entry(EntryKind::Agent, "final answer"),
        wire_entry(EntryKind::Tool, "trailing tool"),
    ];

    let (last_one, cut) = select_transcript_entries(entries.clone(), 1, true);
    assert_eq!(cut, Some(5), "the next page ends before the kept reply");
    assert_eq!(last_one.len(), 1);
    assert_eq!(last_one[0].kind, EntryKind::Agent);
    assert_eq!(last_one[0].text, "final answer");

    let (last_two, cut) = select_transcript_entries(entries.clone(), 2, true);
    assert_eq!(cut, Some(3));
    assert_eq!(last_two.len(), 2);
    assert_eq!(last_two[0].text, "second answer");
    assert_eq!(last_two[1].text, "final answer");

    let (all, cut) = select_transcript_entries(entries.clone(), 3, true);
    assert_eq!((all.len(), cut), (3, None), "no older reply was left out");

    let (unfiltered, _) = select_transcript_entries(entries, 2, false);
    assert_eq!(unfiltered.len(), 2);
    assert_eq!(unfiltered[0].text, "final answer");
    assert_eq!(unfiltered[1].text, "trailing tool");
}

#[test]
fn summary_from_view_preserves_non_empty_last_message() {
    let id = SecretKey::generate().public();
    let with_reply = summary_from_view(
        id,
        "build-box",
        AgentView {
            id: "s1@build-box".into(),
            key: "s1".into(),
            harness: "codex".into(),
            machine: "build-box".into(),
            state: "idle".into(),
            title: Some("Plan".into()),
            last_message: "Full tailored plan.".into(),
            files_changed: 0,
            question: None,
            turns: 5,
            error: None,
        },
    );
    assert_eq!(
        with_reply.last_message.as_deref(),
        Some("Full tailored plan.")
    );
    assert_eq!(with_reply.turns, 5);

    let empty_reply = summary_from_view(
        id,
        "build-box",
        AgentView {
            id: "s1@build-box".into(),
            key: "s1".into(),
            harness: "codex".into(),
            machine: "build-box".into(),
            state: "working".into(),
            title: None,
            last_message: String::new(),
            files_changed: 0,
            question: None,
            turns: 4,
            error: None,
        },
    );
    assert_eq!(empty_reply.last_message, None);
}
