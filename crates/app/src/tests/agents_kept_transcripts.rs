use super::*;
use serde_json::json;

fn store() -> Store {
    Store::new(std::env::temp_dir().join(format!("beep-kept-{}", uuid::Uuid::new_v4())))
}

fn key(session: &str) -> SessionKey {
    SessionKey {
        machine_id: "build-box".into(),
        agent: "claude".into(),
        session: session.into(),
    }
}

fn page(text: &str) -> KeptTranscript {
    KeptTranscript {
        whole: true,
        page: json!({"entries": [{"kind": "user", "text": text}], "earlier": 0}),
        cursor: Some(SessionCursor {
            start: 0,
            next: 1,
            fingerprint: "f".into(),
            prefix_next: 0,
            prefix_fingerprint: String::new(),
        }),
    }
}

#[test]
fn a_kept_page_comes_back_and_goes_with_its_session() {
    let mut kept = store();
    assert!(kept.read(&key("s1")).is_none());

    kept.write(&key("s1"), &page("hello")).unwrap();
    kept.write(&key("s1"), &page("again")).unwrap();
    let back = kept.read(&key("s1")).expect("the page is kept");
    assert_eq!(back.page["entries"][0]["text"], "again");
    assert_eq!(back.cursor.map(|cursor| cursor.next), Some(1));
    assert!(kept.read(&key("s2")).is_none());

    kept.forget(&key("s1"));
    assert!(kept.read(&key("s1")).is_none());
    // A follow ending after the delete does not write it back.
    kept.write(&key("s1"), &page("late")).unwrap();
    assert!(kept.read(&key("s1")).is_none());
    let _ = fs::remove_dir_all(&kept.dir);
}
