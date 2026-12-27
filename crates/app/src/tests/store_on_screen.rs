use super::*;
use serde_json::json;

#[test]
fn held_events_coalesce_and_drain_in_causal_order() {
    let told = OnScreen::default();
    told.record("w1", false);

    told.hold_latest("w1", "notes", json!([1]));
    told.hold_keyed("w1", "sessions-changed", "s1".into(), json!("s1-old"));
    told.hold_queued("w1", "outbox-changed", json!({ "rev": 1 }));
    told.hold_keyed("w1", "sessions-changed", "s2".into(), json!("s2"));
    told.hold_latest("w1", "notes", json!([1, 2]));
    told.hold_keyed("w1", "sessions-changed", "s1".into(), json!("s1-new"));
    told.hold_queued("w1", "outbox-changed", json!({ "rev": 2 }));

    let drained = told.take_held("w1");
    assert_eq!(
        drained,
        vec![
            ("outbox-changed", json!({ "rev": 1 })),
            ("sessions-changed", json!("s2")),
            ("notes", json!([1, 2])),
            ("sessions-changed", json!("s1-new")),
            ("outbox-changed", json!({ "rev": 2 })),
        ]
    );
    assert!(told.take_held("w1").is_empty());
}

#[test]
fn clearing_a_window_drops_its_held_events() {
    let told = OnScreen::default();
    told.record("w1", false);
    told.hold_latest("w1", "notes", json!([1]));
    told.hold_queued("w1", "agent-started", json!({ "id": "a" }));

    told.clear("w1");
    assert!(told.take_held("w1").is_empty());
    assert!(!told.is_hidden("w1"));
}

#[test]
fn overflowing_keyed_slots_caps_size_and_marks_reconnected() {
    let told = OnScreen::default();
    for i in 0..(MAX_KEYED_PER_WINDOW + 10) {
        told.hold_keyed("w1", "sessions-changed", format!("s-{i}"), json!(i));
    }

    let drained = told.take_held("w1");
    let keyed_count = drained
        .iter()
        .filter(|(event, _)| *event == "sessions-changed")
        .count();
    assert_eq!(keyed_count, MAX_KEYED_PER_WINDOW);
    assert!(drained.iter().any(|(event, _)| *event == "reconnected"));
}
