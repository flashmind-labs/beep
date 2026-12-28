use super::*;
use crate::agents::{AgentKind, Begin, Parts, transcript_reply};
use beep_proto::node::{
    agent::{Detail, Entry, EntryKind, FieldPatch, SessionsReply},
    local_link,
};
use std::{collections::BTreeMap, path::Path};

fn page(earlier: u64, text: &[&str]) -> SessionSnapshot {
    let entries: Vec<_> = text
        .iter()
        .map(|text| Entry::new(EntryKind::Agent, (*text).into()))
        .collect();
    let mut snapshot = SessionSnapshot {
        source: SessionSource::Owned(Box::default()),
        cursor: SessionCursor {
            start: earlier,
            next: earlier + entries.len() as u64,
            fingerprint: String::new(),
            prefix_next: earlier,
            prefix_fingerprint: String::new(),
        },
        entries,
        earlier,
        resumed: false,
        controls: false,
        detail: Detail::Full,
    };
    snapshot.cursor = held(&snapshot).cursor;
    snapshot
}

/// The window a reader holds after receiving `snapshot`.
fn held(snapshot: &SessionSnapshot) -> Window {
    let (mut window, _) = retain(snapshot.clone(), None).unwrap();
    window.hold(snapshot.earlier).unwrap();
    window
}

fn request(after: Option<SessionCursor>) -> FollowSession {
    FollowSession {
        agent: "example".into(),
        session: "example".into(),
        last: 200,
        after,
        patches: false,
        shown: true,
        detail: Detail::Full,
    }
}

#[test]
fn reconnect_validates_the_retained_prefix_and_only_sends_new_entries() {
    let before = page(3, &["one", "two"]);
    let after = page(3, &["one", "two", "three"]);
    let (_, update) =
        next_update(after.clone(), None, &request(Some(before.cursor.clone()))).unwrap();
    let SessionUpdate::Snapshot(update) = update else {
        panic!("expected snapshot")
    };
    assert!(update.resumed);
    assert_eq!(update.earlier, 5);
    assert_eq!(update.entries[0].text, "three");
    for cursor in [
        page(3, &["changed", "two"]).cursor,
        page(0, &["missing"]).cursor,
        SessionCursor {
            next: 99,
            ..before.cursor.clone()
        },
    ] {
        let (_, update) = next_update(after.clone(), None, &request(Some(cursor))).unwrap();
        let SessionUpdate::Snapshot(update) = update else {
            panic!("expected snapshot")
        };
        assert!(!update.resumed);
        assert_eq!(update.earlier, 3);
        assert_eq!(update.entries.len(), 3);
    }
}

#[test]
fn a_changed_token_count_sends_only_itself() {
    let before = page(0, &["one"]);
    let mut after = before.clone();
    let SessionSource::Owned(info) = &mut after.source else {
        panic!("an owned session")
    };
    info.tokens = 900;
    info.state.summary = "Edit a.rs".into();
    let request = FollowSession {
        detail: Detail::Turns,
        patches: true,
        ..request(None)
    };
    let mut sent = Sent::default();
    let (window, update) = next_update(before, None, &request).unwrap();
    sent.rewrite(update, window.kept(), Detail::Turns, &[])
        .unwrap()
        .expect("the first snapshot");
    let (window, update) = next_update(after.clone(), Some(window), &request).unwrap();
    let update = sent
        .rewrite(update, window.kept(), Detail::Turns, &[])
        .unwrap();
    let Some(SessionUpdate::Patch(patch)) = update else {
        panic!("expected a patch: {update:?}")
    };
    assert_eq!((patch.source, patch.ops.len()), (None, 0));
    let field = |path: &[u16], value: Vec<u8>| FieldPatch {
        path: path.to_vec(),
        value,
    };
    assert_eq!(
        patch.fields,
        [
            field(&[5, 1], rmp_serde::to_vec("Edit a.rs").unwrap()),
            field(&[10], rmp_serde::to_vec(&900u64).unwrap()),
        ]
    );

    // Text that grows goes as what it grew by, also once the cache left.
    let mut window = window;
    window.evict();
    after.entries[0].text = "one more".into();
    let (window, update) = next_update(after, Some(window), &request).unwrap();
    let update = sent
        .rewrite(update, window.kept(), Detail::Turns, &[])
        .unwrap();
    let Some(SessionUpdate::Patch(patch)) = update else {
        panic!("expected a patch: {update:?}")
    };
    let appended = EntryPatch::AppendText {
        index: 0,
        text: " more".into(),
    };
    assert_eq!((patch.ops, patch.fields), (vec![appended], Vec::new()));
}

/// An ACP adapter whose turn runs one command. It prints 100 KB once a line
/// comes on the pipe `$1`, says a word on the next one and ends on a third.
const PRINTING: &str = r#"
id() { printf '%s\n' "$line" | sed -nE 's/.*"id":("[^"]*"|[0-9]+).*/\1/p'; }
reply() { printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$(id)" "$1"; }
update() { printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s","update":%s}}\n' "$1"; }
output() { update '{"sessionUpdate":"tool_call_update","toolCallId":"t1","status":"'"$1"'","content":[{"type":"content","content":{"type":"text","text":"'"$2"'"}}]}'; }
exec 3<>"$1"
while read -r line; do
  case "$line" in
    *'"initialize"'*) reply '{"protocolVersion":1,"agentCapabilities":{}}' ;;
    *'"session/new"'*) reply '{"sessionId":"s"}' ;;
    *'"session/prompt"'*)
      update '{"sessionUpdate":"tool_call","toolCallId":"t1","title":"make big","kind":"execute","status":"in_progress","rawInput":{"command":"make big"}}'
      read -r _ <&3
      output in_progress "head-mark $(head -c 100000 /dev/zero | tr '\0' x)"
      read -r _ <&3
      update '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"still building"}}'
      read -r _ <&3
      output completed "final-mark"
      reply '{"stopReason":"end_turn"}' ;;
    *'"id"'*) reply '{}' ;;
  esac
done
"#;

/// Lets `PRINTING` go on.
async fn go(gate: &Path) {
    let gate = gate.to_owned();
    tokio::task::spawn_blocking(move || std::fs::write(gate, "go\n").unwrap())
        .await
        .unwrap();
}

/// The next update that is not a heartbeat, and its bytes on the wire.
async fn received(rx: &mut LinkRx) -> (SessionUpdate, usize) {
    loop {
        let update = timeout(Duration::from_secs(4), rx.recv::<SessionUpdate>())
            .await
            .expect("an update in time")
            .expect("the update reads")
            .expect("the follow is open");

        if update != SessionUpdate::KeepAlive {
            let bytes = rmp_serde::to_vec(&update).unwrap().len();
            return (update, bytes);
        }
    }
}

/// The entry a patch puts at `at`.
fn replaced(update: &SessionUpdate, at: u64) -> Option<&Entry> {
    let SessionUpdate::Patch(patch) = update else {
        panic!("expected a patch: {update:?}")
    };
    assert!(
        !patch.ops.is_empty() || !patch.fields.is_empty() || patch.source.is_some(),
        "an empty patch"
    );
    patch.ops.iter().find_map(|op| match op {
        EntryPatch::Replace { index, entry } if *index == at => Some(entry),
        _ => None,
    })
}

#[cfg(unix)]
#[tokio::test]
async fn closed_output_is_not_sent() {
    let work = tempfile::tempdir().unwrap();
    let gate = work.path().join("gate");
    let made = std::process::Command::new("mkfifo").arg(&gate).status();
    assert!(made.unwrap().success());
    let kind = AgentKind {
        name: "codex".into(),
        program: "sh".into(),
        args: vec![
            "-c".into(),
            PRINTING.into(),
            "fake-adapter".into(),
            gate.display().to_string(),
        ],
        env: BTreeMap::new(),
        compact: None,
        compact_models: Vec::new(),
        default_model: None,
        bridge: None,
    };
    let agents = Arc::new(Agents::new(Parts {
        kinds: vec![kind],
        ..Parts::default()
    }));
    let begin = Begin {
        prompt: Some("go".into()),
        ..Begin::default()
    };
    let session = agents
        .starter
        .start(
            &agents.catalog.kinds()[0],
            Some(work.path().to_str().unwrap()),
            begin,
        )
        .await
        .unwrap();
    let id = session.id.clone();
    let mut live = session.live.clone();
    let mut holds = async |wanted: &str| {
        let held = watched::wait_for(&mut live, |live| {
            let entries = live.transcript(10).0;
            entries.iter().any(|entry| entry.text.contains(wanted))
        });
        timeout(Duration::from_secs(4), held)
            .await
            .expect("the entry in time")
            .expect("the session lives");
    };
    holds("make big").await;

    let link = local_link();
    let (mut tx, mut rx) = link.caller;
    let (node_tx, node_rx) = link.node;
    let serving = tokio::spawn(serve_follow(node_tx, node_rx, agents.clone()));
    tx.send(&FollowSession {
        agent: "codex".into(),
        session: id.clone(),
        last: 40,
        after: None,
        patches: true,
        shown: true,
        detail: Detail::Turns,
    })
    .await
    .unwrap();
    let (update, mut bytes) = received(&mut rx).await;
    let SessionUpdate::Snapshot(snapshot) = update else {
        panic!("expected a snapshot: {update:?}")
    };
    assert_eq!(snapshot.detail, Detail::Turns);
    let tool = snapshot
        .entries
        .iter()
        .position(|entry| entry.kind == EntryKind::Tool)
        .expect("the running call shows");
    let at = snapshot.earlier + tool as u64;

    go(&gate).await;
    holds("head-mark").await;
    go(&gate).await;

    // What it says next shows everything before it was weighed.
    loop {
        let (update, more) = received(&mut rx).await;
        bytes += more;
        replaced(&update, at);

        if format!("{update:?}").contains("still building") {
            break;
        }
    }
    assert!(bytes < 4096, "{bytes} bytes of a closed row");

    tx.send(&FollowControl::Open(vec![at])).await.unwrap();
    let (update, _) = received(&mut rx).await;
    let entry = replaced(&update, at).expect("the opened call");
    assert!(entry.text.contains("head-mark") && !entry.tool.as_ref().unwrap().omitted);

    go(&gate).await;
    loop {
        let (update, _) = received(&mut rx).await;

        if let Some(entry) = replaced(&update, at)
            && entry.text.contains("[completed]")
        {
            assert!(entry.text.contains("final-mark"), "{}", entry.text);
            break;
        }
    }

    // A page that ends inside the turn answers for every position.
    for before in [None, Some(at)] {
        let reply = transcript_reply(&agents.transcripts, &id, 50, false, before, Detail::Turns);
        let SessionsReply::Transcript {
            entries, earlier, ..
        } = reply.await
        else {
            panic!("not a transcript")
        };
        let spans: u64 = entries.iter().map(crate::agents::detail::span).sum();
        let end = before.unwrap_or_else(|| watched::read(&session.live, |live| live.next_entry()));
        assert_eq!(u64::from(earlier) + spans, end);
    }

    serving.abort();
}
