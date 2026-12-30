use super::*;
use crate::agents::{AgentKind, Begin, Parts, transcript_reply};
use beep_proto::node::{
    agent::{Detail, Entry, EntryKind, FieldPatch, SessionsReply},
    local_link,
};
use std::collections::BTreeMap;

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

/// A resumed stream starts past what its reader holds.
#[test]
fn a_cut_before_where_the_stream_starts_comes_as_a_delta() {
    let mut sent = Sent::default();
    let window = held(&page(0, &["one", "two", "three"]));
    let resumed = window.suffix(3, true, true);
    let start = SessionUpdate::Snapshot(Box::new(resumed));
    sent.rewrite(start, window.kept(), Detail::Turns, &[])
        .unwrap();

    let shorter = held(&page(0, &["one"]));
    let patch = SessionPatch {
        source: None,
        cursor: shorter.cursor.clone(),
        ops: vec![EntryPatch::Truncate { next: 1 }],
        fields: Vec::new(),
    };
    let update = sent
        .rewrite(
            SessionUpdate::Patch(Box::new(patch)),
            shorter.kept(),
            Detail::Turns,
            &[],
        )
        .unwrap();
    let Some(SessionUpdate::Delta(delta)) = update else {
        panic!("expected a delta: {update:?}")
    };
    assert_eq!((delta.earlier, delta.entries.len()), (1, 0));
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
/// comes on the pipe `$1`, says a word on the next one, ends it and fails
/// another on a third, and ends the turn on a fourth, after a long answer
/// when that line says `long`.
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
      update '{"sessionUpdate":"tool_call","toolCallId":"t2","title":"make check","kind":"execute","status":"failed","content":[{"type":"content","content":{"type":"text","text":"fail-mark"}}]}'
      read -r word <&3
      if [ "$word" = long ]; then
        update '{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"'"$(printf 'tail\\n%.0s' $(seq 90))"'"}}'
        read -r _ <&3
      fi
      reply '{"stopReason":"end_turn"}' ;;
    *'"id"'*) reply '{}' ;;
  esac
done
"#;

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

/// A session on `PRINTING` whose command has started, with the pipe that
/// lets it go on.
struct Printing {
    work: tempfile::TempDir,
    agents: Arc<Agents>,
    session: Arc<crate::agents::Session>,
}

/// A follow of it over `serve_follow`.
struct Following {
    tx: LinkTx,
    rx: LinkRx,
    serving: tokio::task::JoinHandle<Result<()>>,
}

impl Printing {
    async fn start() -> Self {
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
        let printing = Self {
            work,
            agents,
            session,
        };
        printing.holds("make big").await;
        printing
    }

    async fn go(&self) {
        self.say("go").await;
    }

    async fn say(&self, word: &str) {
        let gate = self.work.path().join("gate");
        let line = format!("{word}\n");
        tokio::task::spawn_blocking(move || std::fs::write(gate, line).unwrap())
            .await
            .unwrap();
    }

    /// Waits for an entry that holds `wanted`.
    async fn holds(&self, wanted: &str) {
        let mut live = self.session.live.clone();
        let held = watched::wait_for(&mut live, |live| {
            let entries = live.transcript(10).0;
            entries.iter().any(|entry| entry.text.contains(wanted))
        });
        timeout(Duration::from_secs(4), held)
            .await
            .expect("the entry in time")
            .expect("the session lives");
    }

    /// Follows at `detail` from `after`, asking at once for `open`.
    async fn follow(
        &self,
        detail: Detail,
        after: Option<SessionCursor>,
        open: &[u64],
    ) -> Following {
        let link = local_link();
        let (mut tx, rx) = link.caller;
        let (node_tx, node_rx) = link.node;
        let serving = tokio::spawn(serve_follow(node_tx, node_rx, self.agents.clone()));
        tx.send(&FollowSession {
            agent: "codex".into(),
            session: self.session.id.clone(),
            last: 40,
            after,
            patches: true,
            shown: true,
            detail,
        })
        .await
        .unwrap();

        if !open.is_empty() {
            tx.send(&FollowControl::Open(open.to_vec())).await.unwrap();
        }

        Following { tx, rx, serving }
    }
}

/// The snapshot a follow starts with.
async fn first(follow: &mut Following) -> (SessionSnapshot, usize) {
    let (update, bytes) = received(&mut follow.rx).await;
    let SessionUpdate::Snapshot(snapshot) = update else {
        panic!("expected a snapshot: {update:?}")
    };
    (*snapshot, bytes)
}

fn tool_at(snapshot: &SessionSnapshot) -> u64 {
    let tool = snapshot
        .entries
        .iter()
        .position(|entry| entry.kind == EntryKind::Tool)
        .expect("the call shows");
    snapshot.earlier + tool as u64
}

/// A body is whole when nothing was left out of it.
fn whole(entry: &Entry, mark: &str) -> bool {
    entry.text.contains(mark) && !entry.tool.as_ref().is_some_and(|call| call.omitted)
}

/// The positions a reader holds are dense up to the cursor.
fn assert_dense(snapshot: &SessionSnapshot, held: u64) {
    let spans: u64 = snapshot
        .entries
        .iter()
        .map(crate::agents::detail::span)
        .sum();
    assert!(
        snapshot.earlier <= held,
        "a gap before {}",
        snapshot.earlier
    );
    assert_eq!(snapshot.earlier + spans, snapshot.cursor.next);
}

#[cfg(unix)]
#[tokio::test]
async fn a_resumed_reader_gets_what_it_opened() {
    let printing = Printing::start().await;
    let mut away = printing.follow(Detail::Turns, None, &[]).await;
    let (before, _) = first(&mut away).await;
    let at = tool_at(&before);

    // It leaves while the closed call prints, and the call ends without it.
    printing.go().await;
    printing.holds("head-mark").await;
    drop((away.tx, away.rx));
    let _ = timeout(Duration::from_secs(4), away.serving).await.unwrap();
    for _ in 0..3 {
        printing.go().await;
    }
    let mut live = printing.session.live.clone();
    let idle = watched::wait_for(&mut live, |live| live.status() == Status::Idle);
    timeout(Duration::from_secs(4), idle)
        .await
        .unwrap()
        .unwrap();

    let mut back = printing
        .follow(Detail::Turns, Some(before.cursor.clone()), &[])
        .await;
    let (resumed, _) = first(&mut back).await;
    assert!(resumed.resumed);
    assert_dense(&resumed, before.cursor.next);
    let row = &resumed.entries[usize::try_from(at - resumed.earlier).unwrap()];
    assert!(
        row.text.contains("[completed]") && !row.text.contains("final-mark"),
        "{}",
        row.text
    );

    // Nothing changed since, so the call it opened comes on its own.
    let mut again = printing
        .follow(Detail::Turns, Some(resumed.cursor.clone()), &[at])
        .await;
    let (snapshot, _) = first(&mut again).await;
    assert!(snapshot.resumed);
    assert_dense(&snapshot, resumed.cursor.next);
    // This stream carried nothing that far back, so it comes as a delta.
    let (update, _) = received(&mut again.rx).await;
    let SessionUpdate::Delta(delta) = update else {
        panic!("expected a delta: {update:?}")
    };
    assert_eq!(delta.earlier, at);
    assert_dense(&delta, resumed.cursor.next);
    let entry = &delta.entries[0];
    assert!(whole(entry, "final-mark"), "{}", entry.text);
}

#[cfg(unix)]
#[tokio::test]
async fn closed_output_is_not_sent() {
    let printing = Printing::start().await;
    let (session, agents) = (&printing.session, &printing.agents);
    let id = session.id.clone();
    let mut full = printing.follow(Detail::Full, None, &[]).await;
    let (snapshot, _) = first(&mut full).await;
    assert_eq!(snapshot.detail, Detail::Full);
    let mut reader = printing.follow(Detail::Turns, None, &[]).await;
    let (snapshot, mut bytes) = first(&mut reader).await;
    assert_eq!(snapshot.detail, Detail::Turns);
    let at = tool_at(&snapshot);
    let Following {
        mut tx,
        mut rx,
        serving,
    } = reader;

    printing.go().await;
    printing.holds("head-mark").await;
    printing.go().await;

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

    printing.go().await;
    let (mut ended, mut failed) = (false, false);

    // The opened call ends whole, and the one that fails comes whole unasked.
    while !(ended && failed) {
        let (update, _) = received(&mut rx).await;

        if let Some(entry) = replaced(&update, at)
            && entry.text.contains("[completed]")
        {
            assert!(whole(entry, "final-mark"), "{}", entry.text);
            ended = true;
        }

        if let SessionUpdate::Patch(patch) = &update {
            failed |= patch.ops.iter().any(
                |op| matches!(op, EntryPatch::Replace { entry, .. } if whole(entry, "fail-mark")),
            );
        }
    }
    // An answer longer than the opening leaves the failed step before it.
    printing.say("long").await;
    printing.holds("tail\ntail").await;
    let mut late = printing.follow(Detail::Turns, None, &[]).await;
    let (snapshot, _) = first(&mut late).await;
    assert!(
        snapshot
            .entries
            .iter()
            .all(|entry| entry.kind != EntryKind::Tool),
        "{:?}",
        snapshot.entries
    );
    late.serving.abort();
    printing.go().await;

    // A `Full` reader gets every entry whole, and the source whole.
    let (mut printed, mut failed) = (false, false);

    while !(printed && failed) {
        let (update, _) = received(&mut full.rx).await;
        let SessionUpdate::Patch(patch) = update else {
            panic!("expected a patch: {update:?}")
        };
        assert_eq!(patch.fields, Vec::new());

        for op in &patch.ops {
            let text = match op {
                EntryPatch::Replace { entry, .. } => {
                    assert!(entry.fold.is_none() && whole(entry, ""));
                    &entry.text
                }
                EntryPatch::AppendText { text, .. } => text,
                EntryPatch::Truncate { .. } => continue,
            };
            printed |= text.contains("head-mark");
            failed |= text.contains("fail-mark");
        }
    }

    // A page that ends inside the turn answers for every position.
    for before in [None, Some(at)] {
        let reply = transcript_reply(
            &agents.transcripts,
            &id,
            50,
            false,
            before,
            Detail::Turns,
            0,
        );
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
    full.serving.abort();
}
