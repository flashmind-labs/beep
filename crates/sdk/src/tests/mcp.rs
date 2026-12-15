use super::{
    ClientState, EventHub, EventState, LogLevel, MAX_EVENT_HISTORY, McpOptions, RESOURCE_EVENTS,
    RESOURCE_PROJECTS,
};
use crate::types::{CompanionEvent, EventFilter, RecordedEvent};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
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
