use super::sources::{SummaryCache, source_summary};
use super::*;
use crate::agents::Parts;
use beep_proto::node::agent::{Entry, EntryKind};
use std::collections::BTreeSet;

#[tokio::test]
async fn event_sources_are_shared_and_stop_with_the_last_subscription() {
    let root = tempfile::tempdir().unwrap();
    let agents = Arc::new(Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            crate::logs::claude::Store::locate_in(root.path()),
            crate::logs::found::Stores::at(Some(root.path()), None, None),
        ),
        ..Parts::default()
    }));
    let first = agents.bridge.watch_event_sources().await.unwrap();
    let second = agents.bridge.watch_event_sources().await.unwrap();
    assert!(Arc::ptr_eq(&first, &second));
    let weak = Arc::downgrade(&first);
    drop(first);
    assert!(weak.upgrade().is_some());
    drop(second);
    assert!(weak.upgrade().is_none());
    let restarted = agents.bridge.watch_event_sources().await.unwrap();
    assert!(!std::sync::Weak::ptr_eq(&weak, &Arc::downgrade(&restarted)));
}

#[cfg(unix)]
#[tokio::test]
async fn an_external_process_exit_publishes_agent_and_summary_events() {
    let root = tempfile::tempdir().unwrap();
    let agents = Arc::new(Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            crate::logs::claude::Store::locate_in(root.path()),
            crate::logs::found::Stores::at(Some(root.path()), None, None),
        ),
        ..Parts::default()
    }));
    let _lease = agents.bridge.watch_event_sources().await.unwrap();
    let mut changes = agents.events.subscribe();
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", "read message"])
        .stdin(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    agents
        .bridge
        .observe_external(&[beep_proto::node::agent::ExternalSession {
            id: "external-example".into(),
            agent: "codex".into(),
            cwd: root.path().to_string_lossy().into_owned(),
            pid: child.id(),
            ..Default::default()
        }]);
    assert_eq!(
        agents.bridge.observed_work_roots(),
        [root.path().to_owned()]
    );
    drop(child.stdin.take());
    timeout(Duration::from_secs(5), async {
        loop {
            let event = changes.recv().await.unwrap();

            if event.topic == beep_proto::node::events::Topic::keyed("agent", "external-example") {
                break;
            }
        }

        loop {
            let event = changes.recv().await.unwrap();

            if event.topic.name() == "agents" {
                break;
            }
        }
    })
    .await
    .unwrap();
    child.wait().await.unwrap();
    assert!(agents.bridge.observed_work_roots().is_empty());
}

#[tokio::test]
async fn summary_cache_rescans_only_changed_harnesses_and_tracks_file_changes() {
    let root = tempfile::tempdir().unwrap();
    let codex = root.path().join("codex");
    let sessions = codex.join("sessions/2026/11/01");
    let flsh = root.path().join("flsh");
    let project = flsh.join("project");
    std::fs::create_dir_all(&sessions).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    let codex_file = sessions.join("rollout-example.jsonl");
    std::fs::write(&codex_file, "{\"type\":\"session_meta\",\"payload\":{\"id\":\"codex-example\",\"cwd\":\"/srv/project\",\"source\":\"cli\"}}\n").unwrap();
    let flsh_file = project.join("example.jsonl");
    let flsh_session = |id: &str, title: &str| {
        format!(
            "{{\"subtype\":\"session_metadata\",\"sessionId\":\"{id}\",\"metadata\":{{\"working_dir\":\"/srv/project\",\"title\":\"{title}\"}}}}\n{{\"type\":\"user\",\"timestamp\":\"2026-11-01T00:00:00Z\",\"message\":{{\"content\":\"Hello\"}}}}\n"
        )
    };
    std::fs::write(&flsh_file, flsh_session("flsh-example", "Original")).unwrap();
    let agents = Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            Default::default(),
            crate::logs::found::Stores::at(Some(&codex), None, Some(&flsh)),
        ),
        ..Parts::default()
    });
    let mut cache = SummaryCache::default();
    let initial = cache.read(&agents.bridge, &BTreeSet::new()).await.unwrap();
    assert_eq!(initial.len(), 2);

    // An unrelated harness write must not walk the flsh store again.
    std::fs::remove_file(&flsh_file).unwrap();
    std::fs::write(
        project.join("new.jsonl"),
        flsh_session("flsh-new", "New session"),
    )
    .unwrap();
    std::fs::write(
        codex.join("session_index.jsonl"),
        "{\"id\":\"codex-example\",\"thread_name\":\"Renamed session\"}\n",
    )
    .unwrap();
    let summary = cache
        .read(&agents.bridge, &BTreeSet::from([Agent::Codex]))
        .await
        .unwrap();
    assert_eq!(
        summary
            .iter()
            .find(|session| session.id == "codex-example")
            .unwrap()
            .title
            .as_deref(),
        Some("Renamed session")
    );
    assert!(summary.iter().any(|session| session.id == "flsh-example"));
    assert!(!summary.iter().any(|session| session.id == "flsh-new"));

    let summary = cache
        .read(&agents.bridge, &BTreeSet::from([Agent::Flsh]))
        .await
        .unwrap();
    assert!(!summary.iter().any(|session| session.id == "flsh-example"));
    assert!(summary.iter().any(|session| session.id == "flsh-new"));

    let renamed = sessions.join("rollout-renamed.jsonl");
    std::fs::rename(&codex_file, &renamed).unwrap();
    assert_eq!(
        cache
            .read(&agents.bridge, &BTreeSet::from([Agent::Codex]))
            .await
            .unwrap(),
        summary
    );
    std::fs::remove_file(&renamed).unwrap();
    let summary = cache
        .read(&agents.bridge, &BTreeSet::from([Agent::Codex]))
        .await
        .unwrap();
    assert_eq!(summary.len(), 1);
    assert_eq!(summary[0].id, "flsh-new");
}

#[tokio::test]
async fn cached_source_notifications_follow_file_creation_title_changes_and_removal() {
    let root = tempfile::tempdir().unwrap();
    let sessions = root.path().join("sessions/2026/11/01");
    std::fs::create_dir_all(&sessions).unwrap();
    let agents = Arc::new(Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            Default::default(),
            crate::logs::found::Stores::at(Some(root.path()), None, None),
        ),
        ..Parts::default()
    }));
    let mut changes = agents.events.subscribe();
    let _source = agents.bridge.watch_event_sources().await.unwrap();
    async fn changed(changes: &mut tokio::sync::broadcast::Receiver<crate::events::Change>) {
        timeout(Duration::from_secs(5), async {
            loop {
                if changes.recv().await.unwrap().topic.name() == "agents" {
                    return;
                }
            }
        })
        .await
        .unwrap();
    }
    changed(&mut changes).await;

    let file = sessions.join("rollout-example.jsonl");
    std::fs::write(&file, "{\"type\":\"session_meta\",\"payload\":{\"id\":\"example\",\"cwd\":\"/srv/project\",\"source\":\"cli\"}}\n").unwrap();
    changed(&mut changes).await;
    std::fs::write(
        root.path().join("session_index.jsonl"),
        "{\"id\":\"example\",\"thread_name\":\"Renamed session\"}\n",
    )
    .unwrap();
    changed(&mut changes).await;
    std::fs::remove_file(&file).unwrap();
    changed(&mut changes).await;
}

#[tokio::test]
async fn listings_follow_what_the_watcher_read_of_the_stores() {
    let root = tempfile::tempdir().unwrap();
    let sessions = root.path().join("sessions/2026/11/01");
    std::fs::create_dir_all(&sessions).unwrap();
    let write = |id: &str| {
        std::fs::write(
            sessions.join(format!("rollout-{id}.jsonl")),
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"/srv/project\",\"source\":\"cli\"}}}}\n"),
        )
        .unwrap();
    };
    let agents = Arc::new(Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            crate::logs::claude::Store::locate_in(root.path()),
            crate::logs::found::Stores::at(Some(root.path()), None, None),
        ),
        ..Parts::default()
    }));
    write("first");
    assert_eq!(agents.listings.sightings().await.unwrap().len(), 1);
    // Unwatched, no copy of a read is kept: the next listing sees the change.
    write("second");
    assert_eq!(agents.listings.sightings().await.unwrap().len(), 2);

    let mut changes = agents.events.subscribe();
    let _source = agents.bridge.watch_event_sources().await.unwrap();
    async fn summarized(changes: &mut tokio::sync::broadcast::Receiver<crate::events::Change>) {
        timeout(Duration::from_secs(5), async {
            loop {
                if changes.recv().await.unwrap().topic.name() == "agents" {
                    return;
                }
            }
        })
        .await
        .unwrap();
    }
    summarized(&mut changes).await;
    assert_eq!(agents.listings.sightings().await.unwrap().len(), 2);

    // Watched, the summary task's read answers: it is ahead of the ping.
    write("third");
    summarized(&mut changes).await;
    assert_eq!(agents.listings.sightings().await.unwrap().len(), 3);
}

#[tokio::test]
async fn source_summaries_ignore_transcript_appends_but_notice_title_changes() {
    use std::{fs::OpenOptions, io::Write};
    let root = tempfile::tempdir().unwrap();
    let sessions = root.path().join("sessions/2026/11/01");
    std::fs::create_dir_all(&sessions).unwrap();
    let file = sessions.join("rollout-example.jsonl");
    std::fs::write(&file, "{\"type\":\"session_meta\",\"payload\":{\"id\":\"example\",\"cwd\":\"/srv/project\",\"source\":\"cli\"}}\n").unwrap();
    let agents = Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            Default::default(),
            crate::logs::found::Stores::at(Some(root.path()), None, None),
        ),
        ..Parts::default()
    });
    let before = source_summary(&agents.bridge).await.unwrap();
    assert_eq!(before.len(), 1);
    let mut writer = OpenOptions::new().append(true).open(file).unwrap();
    writeln!(writer, "{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"agent_message\",\"message\":\"output\"}}}}").unwrap();
    assert_eq!(source_summary(&agents.bridge).await.unwrap(), before);
    std::fs::write(
        root.path().join("session_index.jsonl"),
        "{\"id\":\"example\",\"thread_name\":\"Renamed session\"}\n",
    )
    .unwrap();
    assert_eq!(
        source_summary(&agents.bridge).await.unwrap()[0]
            .title
            .as_deref(),
        Some("Renamed session")
    );
}

#[tokio::test]
async fn database_only_sessions_return_the_existing_transcript_error_and_refresh_metadata() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("project");
    std::fs::create_dir(&folder).unwrap();
    let database = rusqlite::Connection::open(folder.join("sessions.db")).unwrap();
    database.execute_batch("PRAGMA journal_mode = WAL;
        CREATE TABLE session_meta (chat_key TEXT PRIMARY KEY, title TEXT, working_dir TEXT, created_at INTEGER);
        CREATE TABLE sessions (chat_key TEXT, entry_kind TEXT, content TEXT, turn_index INTEGER, created_at INTEGER);
        INSERT INTO session_meta VALUES ('example', 'Original', '/srv/project', 100);").unwrap();
    let agents = Arc::new(Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            Default::default(),
            crate::logs::found::Stores::at(None, None, Some(root.path())),
        ),
        ..Parts::default()
    }));
    assert_eq!(
        source_summary(&agents.bridge).await.unwrap()[0]
            .title
            .as_deref(),
        Some("Original")
    );
    let link = beep_proto::node::local_link();
    let task = tokio::spawn(serve_follow(link.node.0, link.node.1, agents.clone()));
    let (mut tx, mut rx) = link.caller;
    tx.send(&FollowSession {
        agent: "flsh".into(),
        session: "example".into(),
        last: 200,
        after: None,
        patches: false,
        shown: true,
    })
    .await
    .unwrap();
    let update = timeout(Duration::from_secs(5), rx.recv::<SessionUpdate>())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(
        matches!(update, SessionUpdate::Error { reason } if reason.contains("flsh's transcript cannot be read yet"))
    );
    task.await.unwrap().unwrap();
    database
        .execute("UPDATE session_meta SET title = 'Changed'", [])
        .unwrap();
    assert_eq!(
        source_summary(&agents.bridge).await.unwrap()[0]
            .title
            .as_deref(),
        Some("Changed")
    );
}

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
    }
}

#[test]
fn a_metadata_only_edit_changes_the_fingerprint() {
    let before = page(7, &["thinking"]);
    let mut changed = before.clone();
    changed.entries[0].ms = Some(123);
    let (after, update) = next_update(changed, Some(held(&before)), &request(None)).unwrap();
    assert_ne!(after.cursor.fingerprint, before.cursor.fingerprint);
    assert!(matches!(update, SessionUpdate::Delta(ref delta) if delta.entries[0].ms == Some(123)));
}

#[test]
fn structured_tool_updates_change_the_cursor_and_invalidate_old_resume_positions() {
    let mut before = page(0, &["command"]);
    before.entries[0].tool = Some(beep_proto::AgentToolCall {
        name: Some("command".into()),
        input: Some("echo example".into()),
        ..Default::default()
    });
    before.cursor = held(&before).cursor;
    let mut after = before.clone();
    after.entries[0].tool.as_mut().unwrap().result = Some("example".into());
    let (current, delta) = next_update(after.clone(), Some(held(&before)), &request(None)).unwrap();
    assert_ne!(current.cursor.fingerprint, before.cursor.fingerprint);
    assert!(
        matches!(delta, SessionUpdate::Delta(ref delta) if delta.earlier == 0 && delta.entries[0].tool.as_ref().unwrap().result.as_deref() == Some("example"))
    );
    let (_, update) = next_update(after, None, &request(Some(before.cursor))).unwrap();
    assert!(matches!(update, SessionUpdate::Snapshot(ref snapshot) if !snapshot.resumed));
    let mut large = page(0, &["tool", "tool", "tool"]);

    for entry in &mut large.entries {
        entry.tool = Some(beep_proto::AgentToolCall {
            result: Some("x".repeat(RETAINED_BYTES / 2 - 128)),
            ..Default::default()
        });
    }

    let (bounded, _) = retain(large, None).unwrap();
    assert_eq!(bounded.earlier, 1);
    assert_eq!(bounded.entries.len(), 2);
}

#[test]
fn retention_counts_complete_encoded_entries_and_rejects_an_oversized_entry() {
    let entry = Entry::new(EntryKind::Tool, "x".repeat(RETAINED_BYTES / 2 - 64));
    let mut snapshot = page(0, &[]);
    snapshot.entries = vec![entry; 3];
    snapshot.cursor.next = 3;
    let (retained, _) = retain(snapshot, None).unwrap();
    assert_eq!(retained.earlier, 1);
    assert_eq!(retained.entries.len(), 2);
    assert!(rmp_serde::to_vec(&retained.entries).unwrap().len() <= RETAINED_BYTES);
    let mut snapshot = page(0, &[]);
    snapshot.entries = vec![Entry::new(EntryKind::Tool, "x".repeat(RETAINED_BYTES))];
    snapshot.cursor.next = 1;
    assert!(next_update(snapshot, None, &request(None)).is_err());
}

#[test]
fn deltas_replace_same_count_edits_and_truncate_the_suffix() {
    let before = page(3, &["one", "thi"]);
    let (retained, update) = next_update(
        page(3, &["one", "thinking"]),
        Some(held(&before)),
        &request(None),
    )
    .unwrap();
    let SessionUpdate::Delta(update) = update else {
        panic!("expected delta")
    };
    assert_eq!(update.earlier, 4);
    assert_eq!(update.entries[0].text, "thinking");
    assert_eq!(update.cursor, retained.cursor);
    let (_, update) = next_update(page(3, &["one"]), Some(retained), &request(None)).unwrap();
    let SessionUpdate::Delta(update) = update else {
        panic!("expected delta")
    };
    assert_eq!(update.earlier, 4);
    assert!(update.entries.is_empty());
    assert_eq!(update.cursor.next, 4);
}

#[test]
fn readers_over_the_cache_budget_evict_the_least_recently_updated_window() {
    let mut windows = Windows::default();
    let window = || held(&page(0, &["one", "two"]));
    let cost = window().cost();
    windows.keep(1, window(), 2 * cost);
    windows.keep(2, window(), 2 * cost);
    windows.keep(3, window(), 2 * cost);
    assert_eq!(windows.bytes, 2 * cost);

    let oldest = windows.take(1).unwrap();
    assert!(
        oldest.entries.is_empty(),
        "the oldest window dropped its cache"
    );
    assert_eq!(
        oldest.cursor.next, 2,
        "it still knows what its reader holds"
    );
    assert!(!windows.take(3).unwrap().entries.is_empty());
    assert_eq!(windows.bytes, cost, "only the second window still caches");
}

#[test]
fn an_evicted_window_sends_only_new_entries_and_resends_after_an_edit() {
    let before = page(3, &["one", "two"]);
    let evicted = || {
        let mut window = held(&before);
        window.evict();
        window
    };

    let (retained, update) = next_update(
        page(3, &["one", "two", "three"]),
        Some(evicted()),
        &request(None),
    )
    .unwrap();
    let SessionUpdate::Delta(update) = update else {
        panic!("expected delta")
    };
    assert_eq!(update.earlier, 5);
    assert_eq!(update.entries.len(), 1);
    assert!(retained.caches_held(), "it caches again");

    let (_, update) =
        next_update(page(3, &["one", "edited"]), Some(evicted()), &request(None)).unwrap();
    let SessionUpdate::Delta(update) = update else {
        panic!("expected delta")
    };
    assert_eq!(update.earlier, 4);
    assert_eq!(update.entries.len(), 1);
    assert_eq!(update.entries[0].text, "edited");
}

#[test]
fn moving_retention_keeps_overlap_and_gaps_reset_the_snapshot() {
    let before = page(3, &["one", "two", "three"]);
    let (_, update) = next_update(
        page(4, &["two", "three", "four"]),
        Some(held(&before)),
        &request(None),
    )
    .unwrap();
    let SessionUpdate::Delta(update) = update else {
        panic!("expected delta")
    };
    assert_eq!(update.earlier, 6);
    assert_eq!(update.cursor.start, 4);
    assert_eq!(update.entries[0].text, "four");
    for fresh in [
        page(8, &["later"]),
        page(0, &["reset"]),
        page(0, &["reset", "before", "window"]),
    ] {
        assert!(matches!(
            next_update(fresh, Some(held(&before)), &request(None))
                .unwrap()
                .1,
            SessionUpdate::Snapshot(_)
        ));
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

#[tokio::test]
async fn a_resume_window_can_extend_beyond_the_initial_two_hundred_entries() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("projects/project");
    std::fs::create_dir_all(&folder).unwrap();
    let id = "0f3c2a9e-1111-4222-8333-944455556666";
    let line = |n| {
        if n % 2 == 0 {
            format!(
                "{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"entry {n}\"}}}}\n"
            )
        } else {
            format!(
                "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"entry {n}\"}}]}}}}\n"
            )
        }
    };
    let mut text: String = (0..250).map(line).collect();
    let file = folder.join(format!("{id}.jsonl"));
    std::fs::write(&file, &text).unwrap();
    let agents = Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            crate::logs::claude::Store::locate_in(root.path()),
            Default::default(),
        ),
        ..Parts::default()
    });
    let mut request = FollowSession {
        agent: "claude".into(),
        session: id.into(),
        last: 200,
        after: None,
        patches: false,
        shown: true,
    };
    let raw = snapshot(&agents, &request, read_retained()).await.unwrap();
    assert_eq!(raw.entries.len(), 250);
    let (initial, _) = next_update(raw, None, &request).unwrap();
    assert_eq!(initial.cursor.next - initial.cursor.start, 200);
    assert_eq!(initial.cursor.start, 50);
    text.push_str(&line(250));
    std::fs::write(file, text).unwrap();
    request.after = Some(initial.cursor);
    let raw = snapshot(&agents, &request, read_retained()).await.unwrap();
    let (retained, update) = next_update(raw, None, &request).unwrap();
    assert_eq!(retained.cursor.next - retained.cursor.start, 201);
    let SessionUpdate::Snapshot(update) = update else {
        panic!("expected snapshot")
    };
    assert!(update.resumed);
    assert_eq!(update.earlier, 250);
    assert_eq!(update.entries.len(), 1);
}

#[test]
fn patches_send_append_text_without_source_and_isolate_single_entry_edits() {
    let mut req = request(None);
    req.patches = true;

    let (w1, first) = next_update(page(0, &["one", "two", "hello"]), None, &req).unwrap();
    let SessionUpdate::Snapshot(snap) = first else {
        panic!("expected initial snapshot");
    };
    assert!(snap.controls);

    // Appending text to the tail entry emits a tiny AppendText patch with source: None.
    let (w2, second) =
        next_update(page(0, &["one", "two", "hello world"]), Some(w1), &req).unwrap();
    let SessionUpdate::Patch(patch) = second else {
        panic!("expected patch, got {second:?}");
    };
    assert!(patch.source.is_none());
    assert_eq!(
        patch.ops,
        vec![EntryPatch::AppendText {
            index: 2,
            text: " world".into(),
        }]
    );

    // Editing an earlier entry leaves trailing entries out of the patch.
    let mut edited = page(0, &["one", "two", "hello world"]);
    edited.entries[0].tool = Some(beep_proto::AgentToolCall {
        result: Some("done".into()),
        ..Default::default()
    });
    let (w3, third) = next_update(edited, Some(w2), &req).unwrap();
    let SessionUpdate::Patch(patch) = third else {
        panic!("expected patch");
    };
    assert!(patch.source.is_none());
    assert_eq!(patch.ops.len(), 1);
    assert!(matches!(patch.ops[0], EntryPatch::Replace { index: 0, .. }));

    // Truncating emits Truncate without resending retained entries.
    let (_, fourth) = next_update(page(0, &["one"]), Some(w3), &req).unwrap();
    let SessionUpdate::Patch(patch) = fourth else {
        panic!("expected patch");
    };
    assert!(
        patch
            .ops
            .iter()
            .any(|op| matches!(op, EntryPatch::Truncate { next: 1 }))
    );
}

#[test]
fn reconnect_resumes_from_prefix_when_only_tail_entry_mutated() {
    let mut req = request(None);
    req.patches = true;

    let (initial, _) = next_update(page(3, &["one", "two", "hel"]), None, &req).unwrap();
    let after = page(3, &["one", "two", "hello", "four"]);

    // Patch-capable client validates prefix [3, 5) and receives only entries [5, 7).
    req.after = Some(initial.cursor.clone());
    let (_, resumed) = next_update(after.clone(), None, &req).unwrap();
    let SessionUpdate::Snapshot(snap) = resumed else {
        panic!("expected snapshot");
    };
    assert!(snap.resumed);
    assert_eq!(snap.earlier, 5);
    assert_eq!(snap.entries.len(), 2);
    assert_eq!(snap.entries[0].text, "hello");
    assert_eq!(snap.entries[1].text, "four");

    // Legacy client without patches falls back to a full snapshot.
    let legacy = request(Some(initial.cursor));
    let (_, full) = next_update(after, None, &legacy).unwrap();
    let SessionUpdate::Snapshot(snap) = full else {
        panic!("expected snapshot");
    };
    assert!(!snap.resumed);
    assert_eq!(snap.earlier, 3);
    assert_eq!(snap.entries.len(), 4);
}

/// A snapshot read of a session's retained entries, found by listing.
fn read_retained() -> Read<'static> {
    Read {
        followed: None,
        stale: true,
        retained: RETAINED_ENTRIES,
        from: None,
        to: None,
        cached: false,
    }
}

#[test]
fn live_tail_updates_keep_the_cached_retained_prefix() {
    let before = page(0, &["p1", "r1", "p2", "r2"]);
    let prev = held(&before);
    let mut tail_snap = page(3, &["r2", "tool-1", "tool-2"]);
    extend_from_cached(&mut tail_snap, Some(&prev), RETAINED_ENTRIES);
    assert_eq!(tail_snap.earlier, 0);
    assert_eq!(tail_snap.entries.len(), 6);

    let mut req = request(None);
    req.patches = true;
    let (next_window, update) = next_update(tail_snap, Some(prev), &req).unwrap();
    assert_eq!(next_window.cursor.start, 0);
    assert_eq!(next_window.cursor.next, 6);
    let SessionUpdate::Patch(patch) = update else {
        panic!("expected patch");
    };
    assert_eq!(patch.cursor.start, 0);
    assert_eq!(patch.cursor.next, 6);
    assert_eq!(patch.ops.len(), 2);
}

#[tokio::test]
async fn callers_asking_during_a_store_read_share_it() {
    let root = tempfile::tempdir().unwrap();
    let agents = Agents::new(Parts {
        occupancy: crate::occupancy::Occupancy::over(
            crate::logs::claude::Store::locate_in(root.path()),
            crate::logs::found::Stores::at(Some(root.path()), None, None),
        ),
        ..Parts::default()
    });
    let (first, second) = (
        agents.listings.sightings(),
        crate::agents::reach::sighted_folders(&agents.occupancy),
    );
    tokio::pin!(first, second);
    assert!(futures::poll!(first.as_mut()).is_pending());
    assert!(futures::poll!(second.as_mut()).is_pending());

    let running = agents.occupancy.reading_now().unwrap();
    // This handle and the two callers'.
    assert_eq!(Arc::strong_count(&running), 3);
    drop(running);

    first.await.unwrap();
    second.await.unwrap();
}

#[test]
fn initial_snapshot_counts_tool_and_thought_runs_as_single_rows() {
    let turn = |n: usize| {
        let mut items = vec![
            Entry::new(EntryKind::User, format!("prompt {n}")),
            Entry::new(EntryKind::Thought, format!("thought {n}")),
        ];
        items.extend((0..35).map(|step| Entry::new(EntryKind::Tool, format!("tool {n}:{step}"))));
        items.push(Entry::new(EntryKind::Agent, format!("reply {n}")));
        items
    };

    // Six tool-heavy turns (228 raw entries) are 18 folded rows, so `last: 65`
    // includes the whole session (`earlier == 0`) in one initial snapshot.
    let short: Vec<_> = (0..6).flat_map(turn).collect();
    assert_eq!(short.len(), 228);
    let mut short_snap = page(0, &[]);
    short_snap.entries = short;
    short_snap.cursor.next = 228;
    let mut req = request(None);
    req.last = 65;
    let (_, update) = next_update(short_snap, None, &req).unwrap();
    let SessionUpdate::Snapshot(snap) = update else {
        panic!("expected snapshot");
    };
    assert_eq!(snap.earlier, 0);
    assert_eq!(snap.entries.len(), 228);

    // Three folded rows from the tail (`prompt`, `thought + 35 tools`, `reply`)
    // keep the entire progress run intact without pulling in earlier turns.
    let two_turns: Vec<_> = (0..2).flat_map(turn).collect();
    let mut two_snap = page(0, &[]);
    two_snap.entries = two_turns;
    two_snap.cursor.next = 76;
    req.last = 3;
    let (_, update) = next_update(two_snap, None, &req).unwrap();
    let SessionUpdate::Snapshot(snap) = update else {
        panic!("expected snapshot");
    };
    assert_eq!(snap.earlier, 38);
    assert_eq!(snap.entries.len(), 38);
    assert_eq!(snap.entries[0].kind, EntryKind::User);
}

#[test]
fn a_burst_past_the_live_tail_reads_back_to_what_the_view_holds() {
    // The view holds entries up to 100, and the tail now starts at 140.
    assert!(gap(Some(100), 140));
    // The tail starts where the view ends, or before it.
    assert!(!gap(Some(100), 100));
    assert!(!gap(Some(100), 60));
    // A view that holds nothing has nothing to reach.
    assert!(!gap(None, 140));
}
