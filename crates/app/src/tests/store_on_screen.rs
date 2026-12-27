use super::*;
use serde_json::json;
use tokio::sync::mpsc;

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

/// The web host runs with no page connected, and Home still follows titles.
#[test]
fn listeners_hear_events_with_no_window_open() {
    let root = std::path::PathBuf::from("unused");
    let dirs = crate::Dirs {
        data: root.clone(),
        cache: root.clone(),
        home: root,
    };
    let app = App::new(dirs, crate::test_mac::facts(), mpsc::unbounded_channel().0);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = heard.clone();
    app.listen("titled", move |payload| {
        lock(&sink).push(payload.clone());
    });

    emit_only_shown(&app, "titled", 1).expect("sent");
    emit_latest(&app, "titled", 2).expect("sent");
    emit_keyed(&app, "titled", "slot", 3).expect("sent");
    emit_queued(&app, "titled", 4).expect("sent");

    assert_eq!(*lock(&heard), [json!(1), json!(2), json!(3), json!(4)]);
}
