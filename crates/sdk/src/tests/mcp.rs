use super::{
    BoundedLineReader, ClientState, EventHub, EventState, LineRead, LogLevel, MAX_EVENT_HISTORY,
    McpOptions, RESOURCE_EVENTS, RESOURCE_PROJECTS,
};
use crate::types::{CompanionEvent, EventFilter, MachineInfo, RecordedEvent};
use iroh::SecretKey;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, watch};
use tokio_util::task::AbortOnDropHandle;

fn make_hub() -> Arc<EventHub> {
    let (seq_tx, _) = watch::channel(0u64);
    let (live_tx, _) = broadcast::channel(MAX_EVENT_HISTORY);
    Arc::new(EventHub {
        state: Mutex::new(EventState {
            next_seq: 1,
            history: VecDeque::with_capacity(MAX_EVENT_HISTORY),
        }),
        seq_tx,
        live_tx,
        _pump: AbortOnDropHandle::new(tokio::spawn(async {})),
    })
}

#[tokio::test]
async fn read_without_since_returns_newest_tail_and_latest_cursor() {
    let hub = make_hub();
    for _ in 0..120 {
        hub.record(CompanionEvent::ProjectsChanged {
            projects: Vec::new(),
        });
    }

    let (cursor, dropped, events) = hub.read(None, &EventFilter::default(), 50);
    assert_eq!(cursor, 120);
    assert!(!dropped);
    assert_eq!(events.len(), 50);
    assert_eq!(events.first().unwrap().seq, 71);
    assert_eq!(events.last().unwrap().seq, 120);

    // Passing that cursor to since returns nothing new instead of replaying 51..=120.
    let (next_cursor, next_dropped, next_events) =
        hub.read(Some(cursor), &EventFilter::default(), 50);
    assert_eq!(next_cursor, 120);
    assert!(!next_dropped);
    assert!(next_events.is_empty());
}

#[tokio::test]
async fn read_reports_dropped_after_ring_wraparound_for_since_zero_and_none() {
    let hub = make_hub();
    for _ in 0..(MAX_EVENT_HISTORY + 20) {
        hub.record(CompanionEvent::ProjectsChanged {
            projects: Vec::new(),
        });
    }
    let latest = (MAX_EVENT_HISTORY + 20) as u64;

    let (cursor_none, dropped_none, tail) = hub.read(None, &EventFilter::default(), 10);
    assert_eq!(cursor_none, latest);
    assert!(dropped_none);
    assert_eq!(tail.len(), 10);
    assert_eq!(tail.last().unwrap().seq, latest);

    let (cursor_zero, dropped_zero, page) = hub.read(Some(0), &EventFilter::default(), 10);
    assert!(dropped_zero);
    assert_eq!(page.len(), 10);
    assert_eq!(page.first().unwrap().seq, 21);
    assert_eq!(cursor_zero, 30);

    let (cursor_recent, dropped_recent, recent) =
        hub.read(Some(latest - 1), &EventFilter::default(), 10);
    assert_eq!(cursor_recent, latest);
    assert!(!dropped_recent);
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].seq, latest);
}

#[test]
fn client_state_blocks_notifications_until_initialized_and_emits_lag_updates() {
    let mut state = ClientState::new(&McpOptions {
        notify_level: Some(LogLevel::Notice),
    });
    state.log_level = Some(LogLevel::Info);
    state.subscribed_uris.insert(RESOURCE_EVENTS.to_owned());
    state.subscribed_uris.insert(RESOURCE_PROJECTS.to_owned());

    let sample = RecordedEvent {
        seq: 1,
        ts_ms: 1,
        event: CompanionEvent::ProjectsChanged {
            projects: Vec::new(),
        },
    };

    assert!(state.notifications_for(&sample).is_empty());
    assert!(state.lag_notifications().is_empty());

    state.mark_initialized();
    let notes = state.notifications_for(&sample);
    assert_eq!(notes.len(), 3);
    assert_eq!(notes[0]["method"], "notifications/message");
    assert_eq!(notes[1]["params"]["uri"], RESOURCE_EVENTS);
    assert_eq!(notes[2]["params"]["uri"], RESOURCE_PROJECTS);

    let lag = state.lag_notifications();
    assert_eq!(lag.len(), 2);
    assert_eq!(lag[0]["params"]["uri"], RESOURCE_EVENTS);
    assert_eq!(lag[1]["params"]["uri"], RESOURCE_PROJECTS);
}

#[tokio::test]
async fn bounded_line_reader_is_cancellation_safe_across_select_interrupts() {
    let (mut writer, reader) = tokio::io::duplex(256);
    let mut lines = BoundedLineReader::new(BufReader::with_capacity(16, reader), 128);
    let (tx, mut rx) = tokio::sync::mpsc::channel::<()>(4);

    // Write the first chunk without a newline, then interrupt next_line via select!.
    writer.write_all(b"{\"jsonrpc\":\"2.0\",").await.unwrap();
    writer.flush().await.unwrap();
    tx.send(()).await.unwrap();

    tokio::select! {
        biased;
        _ = lines.next_line() => panic!("partial line should not finish before newline"),
        _ = rx.recv() => {}
    }

    // Write the rest of the line and confirm prefix bytes were preserved.
    writer.write_all(b"\"method\":\"ping\"}\n").await.unwrap();
    writer.flush().await.unwrap();
    match lines.next_line().await.unwrap() {
        LineRead::Line(line) => assert_eq!(line, "{\"jsonrpc\":\"2.0\",\"method\":\"ping\"}"),
        other => panic!(
            "expected complete line, got {:?}",
            std::mem::discriminant(&other)
        ),
    }

    // Same check for an oversized line (> 128 bytes) interrupted mid-read.
    writer.write_all(&[b'a'; 80]).await.unwrap();
    writer.flush().await.unwrap();
    tx.send(()).await.unwrap();
    tokio::select! {
        biased;
        _ = lines.next_line() => panic!("partial oversized line should not finish before newline"),
        _ = rx.recv() => {}
    }
    writer.write_all(&[b'b'; 80]).await.unwrap();
    writer.write_all(b"\n").await.unwrap();
    writer.flush().await.unwrap();
    assert!(matches!(
        lines.next_line().await.unwrap(),
        LineRead::TooLong
    ));
}

#[test]
fn event_filter_with_machine_id_does_not_overmatch_duplicate_display_name() {
    let id_one = SecretKey::generate().public();
    let id_two = SecretKey::generate().public();
    let filter = EventFilter {
        machine_id: Some(id_two),
        machine_name: Some("shared-name".into()),
        session_ids: Vec::new(),
        events: None,
    };

    let from_one = CompanionEvent::MachineChanged {
        machine: MachineInfo {
            id: id_one,
            name: "shared-name".into(),
            kind: "node".into(),
            online: true,
            can_host: true,
        },
    };
    let from_two = CompanionEvent::MachineChanged {
        machine: MachineInfo {
            id: id_two,
            name: "shared-name".into(),
            kind: "node".into(),
            online: true,
            can_host: true,
        },
    };

    assert!(!filter.matches(&from_one));
    assert!(filter.matches(&from_two));
}

#[test]
fn tool_catalog_lists_all_companion_and_beep_parity_tools_with_valid_schemas() {
    use std::collections::HashSet;

    let catalog = super::tool_catalog();
    let mut names = HashSet::new();
    for entry in &catalog {
        let name = entry["name"].as_str().expect("tool name");
        assert!(names.insert(name), "duplicate tool name {name}");
        assert!(
            entry["description"]
                .as_str()
                .is_some_and(|d| !d.trim().is_empty()),
            "missing description on {name}"
        );
        assert_eq!(
            entry["inputSchema"]["type"], "object",
            "non-object schema on {name}"
        );
        assert_eq!(
            entry["inputSchema"]["additionalProperties"], false,
            "additionalProperties must be false on {name}"
        );
    }

    for expected in [
        "list_machines",
        "machine_status",
        "list_projects",
        "projects_hosts",
        "projects_create",
        "projects_clone",
        "projects_found",
        "projects_import",
        "harness_info",
        "list_sessions",
        "list_agents",
        "start_agent",
        "agent_status",
        "send_to_agent",
        "stop_agent",
        "wait_for_session",
        "review",
        "read_events",
        "wait_for_event",
        "read_session_transcript",
        "remote_run",
        "remote_run_status",
        "remote_run_cancel",
        "sync_project",
        "send_files",
        "device_list",
        "device_boot",
        "device_shutdown",
        "device_show",
        "device_screenshot",
        "device_tap",
        "device_swipe",
        "device_type",
        "device_press",
        "device_logs",
        "device_ui",
        "device_install",
        "device_launch",
        "device_reset",
        "beep_status",
        "beep_logs",
        "beep_metrics",
        "beep_report",
        "beep_settings",
    ] {
        assert!(
            names.contains(expected),
            "missing expected tool {expected} in tool_catalog()"
        );
    }

    let by_name = |tool: &str| {
        catalog
            .iter()
            .find(|entry| entry["name"] == tool)
            .expect("tool present")
    };
    assert!(by_name("send_to_agent")["inputSchema"]["properties"]["wait"].is_object());
    assert!(by_name("send_to_agent")["inputSchema"]["properties"]["timeout_secs"].is_object());
    assert!(by_name("wait_for_session")["inputSchema"]["properties"]["after_turn"].is_object());
    assert!(
        by_name("read_session_transcript")["inputSchema"]["properties"]["assistant_only"]
            .is_object()
    );
}
