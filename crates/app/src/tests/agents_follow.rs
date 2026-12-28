use super::*;
use crate::agents::{kept_transcripts::KeptTranscript, opened::Row, sessions::EntryRow};
use beep_proto::{AgentToolCall, Calls, Fold, FoldKind, node::agent::ExternalSession};
use serde_json::{Value, json};

fn key() -> SessionKey {
    SessionKey {
        machine_id: "build-box".into(),
        agent: "claude".into(),
        session: SessionId::from("chat"),
    }
}

fn said(kind: EntryKind, text: &str) -> Entry {
    Entry::new(kind, text.into())
}

/// A call as a reader of folds gets it, `body` when it is whole.
fn tool(call: u32, body: Option<&str>) -> Entry {
    let mut entry = said(
        EntryKind::Tool,
        &body.map_or_else(
            || "make [completed]".to_owned(),
            |body| format!("make [completed]\n{body}"),
        ),
    );
    entry.tool = Some(AgentToolCall {
        omitted: body.is_none(),
        call,
        ..AgentToolCall::default()
    });
    entry
}

fn fold(kind: FoldKind, len: u32, first: u32) -> Entry {
    let mut entry = said(EntryKind::Folded, "");
    entry.fold = Some(Fold {
        kind,
        len,
        first,
        ..Fold::default()
    });
    entry
}

/// A message, a turn of five steps behind a fold, and the answer.
fn folded() -> Vec<Entry> {
    vec![
        said(EntryKind::User, "go"),
        fold(FoldKind::Turn, 5, 11),
        said(EntryKind::Agent, "done"),
    ]
}

fn snapshot(entries: Vec<Entry>, earlier: u64, resumed: bool) -> SessionSnapshot {
    let next = earlier + entries.len() as u64;
    SessionSnapshot {
        source: SessionSource::External(Box::new(ExternalSession {
            id: key().session,
            agent: "claude".into(),
            cwd: "/srv/project".into(),
            ..ExternalSession::default()
        })),
        entries,
        earlier,
        cursor: SessionCursor {
            start: 0,
            next,
            fingerprint: String::new(),
            prefix_next: 0,
            prefix_fingerprint: String::new(),
        },
        resumed,
        controls: true,
        detail: Detail::Turns,
    }
}

fn texts(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.text.as_str()).collect()
}

const OPEN: [&str; 7] = [
    "go",
    "make [completed]",
    "make [completed]\nbody-two",
    "halfway",
    "make [completed]",
    "nearly",
    "done",
];

fn rows(entries: &[Entry]) -> Vec<Value> {
    beep_mesh::machine::entries_for(entries.to_vec(), true)
        .into_iter()
        .map(|entry| serde_json::to_value(EntryRow::from(entry)).unwrap())
        .collect()
}

#[tokio::test]
async fn what_was_opened_survives() {
    let (opened, key) = (Opened::default(), key());
    let mut state = FollowState::default();
    let page = unfold(folded());
    state.record_snapshot(&snapshot(page.clone(), 0, false), true, None);

    let turn = folded().swap_remove(1).fold;
    let steps = unfold(vec![
        fold(FoldKind::Run, 2, 11),
        said(EntryKind::Agent, "halfway"),
        tool(13, None),
        said(EntryKind::Agent, "nearly"),
    ]);
    opened.take(&key, turn, 1, steps);
    let run = fold(FoldKind::Run, 2, 11).fold;
    opened.take(&key, run, 1, vec![tool(11, None), tool(12, None)]);
    opened.take_call(&key, 2, &tool(12, Some("body-two")));

    // A delta from before what was opened.
    let patch = SessionPatch {
        source: None,
        cursor: snapshot(page.clone(), 0, false).cursor,
        ops: vec![EntryPatch::Replace {
            index: 0,
            entry: said(EntryKind::User, "go"),
        }],
        fields: Vec::new(),
    };
    let mut delta = state.apply_patch(patch, None).unwrap();
    opened.apply(&key, delta.earlier, &mut delta.entries);
    assert_eq!(texts(&delta.entries), OPEN);

    // A step changed under the fold keeps the fold whole.
    let patch = SessionPatch {
        source: None,
        cursor: delta.cursor,
        ops: vec![EntryPatch::Replace {
            index: 4,
            entry: tool(13, Some("late")),
        }],
        fields: Vec::new(),
    };
    let delta = state.apply_patch(patch, None).unwrap();
    assert_eq!(delta.earlier, 1);
    assert_eq!(delta.entries[0].fold.as_ref().unwrap().len, 5);
    assert_eq!(delta.entries[3], said(EntryKind::Folded, ""));

    // A run holds no message: one that lands under it ends it there.
    let mut run = FollowState::default();
    let held = unfold(vec![fold(FoldKind::Run, 3, 11)]);
    run.record_snapshot(&snapshot(held.clone(), 0, false), true, None);
    let replace = |index, entry| EntryPatch::Replace { index, entry };
    let patch = SessionPatch {
        source: None,
        cursor: snapshot(held, 0, false).cursor,
        ops: vec![
            replace(1, said(EntryKind::Agent, "landed")),
            replace(2, tool(12, None)),
        ],
        fields: Vec::new(),
    };
    run.apply_patch(patch, None).unwrap();
    assert_eq!(run.entries[0].fold.as_ref().unwrap().len, 1);
    assert_eq!(
        run.entries[1..],
        [said(EntryKind::Agent, "landed"), tool(12, None)]
    );

    // A fresh snapshot.
    let mut fresh = page.clone();
    opened.apply(&key, 0, &mut fresh);
    assert_eq!(texts(&fresh), OPEN);

    // The disk copy, read back.
    let dir = tempfile::tempdir().unwrap();
    let kept = Arc::new(KeptTranscripts::new(dir.path().to_owned()));
    let folded_page = json!({ "earlier": 0, "entries": rows(&page) });
    kept.keep(
        key.clone(),
        KeptTranscript {
            page: folded_page,
            cursor: Some(snapshot(page.clone(), 0, false).cursor),
            whole: false,
        },
    );
    let mut keeper = Keeper::new(kept.clone(), key.clone());
    keeper.open(1, &fresh[1..6], Instant::now()).await;
    let read = kept.read(key.clone()).await.unwrap().unwrap();
    assert_eq!(read.page["entries"], Value::Array(rows(&fresh)));
    // A blank row under a fold holds only its kind and no text.
    assert_eq!(rows(&page)[2], json!({ "kind": "folded", "text": "" }));

    // A frame that starts inside a held fold ends it there.
    state.record_snapshot(&snapshot(vec![tool(13, None)], 4, true), false, None);
    assert_eq!(state.entries[1].fold.as_ref().unwrap().len, 3);

    // A range that moved starts with the same call and holds other steps.
    let mut two = fold(FoldKind::Run, 2, 11).fold.unwrap();
    two.commands = Calls {
        calls: 2,
        files: 2,
        failed: 0,
    };
    let row = Row::Fold { fold: two.clone() };
    let thought = said(EntryKind::Thought, "hm");
    assert!(row.answered_by(&[tool(11, None), tool(12, None)]));
    assert!(!row.answered_by(&[thought, tool(11, None)]));
    // One cut short keeps the counts of the whole.
    two.len = 1;
    assert!(Row::Fold { fold: two }.answered_by(&[tool(11, None)]));

    // Another call where one was opened, or a call with no hash, shows slim.
    for (opened_call, now) in [(12, 99), (0, 0)] {
        opened.take(&key, None, 2, vec![tool(opened_call, Some("body-two"))]);
        let mut page = vec![tool(now, None)];
        opened.apply(&key, 2, &mut page);
        assert_eq!(page, [tool(now, None)]);
    }
}
