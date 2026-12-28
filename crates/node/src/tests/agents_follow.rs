use super::*;
use beep_proto::node::agent::{Detail, Entry, EntryKind};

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
