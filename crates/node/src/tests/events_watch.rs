use super::*;
use notify::EventKind;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

#[test]
fn reports_file_changes_without_open_events() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.txt");
    std::fs::write(&file, "initial").unwrap();

    let (tx, rx) = mpsc::channel();
    let mut watcher = FileWatcher::new(false, move |event| {
        if let Ok(event) = event {
            let _ = tx.send(event);
        }
    })
    .unwrap();
    watcher
        .watch(dir.path(), RecursiveMode::NonRecursive)
        .unwrap();

    // Reading existing files must not produce access/open events on Linux.
    for _ in 0..20 {
        let _ = std::fs::read(&file).unwrap();
    }

    // Wait briefly to confirm reads produce no events.
    let read_event = rx.recv_timeout(Duration::from_millis(150));
    #[cfg(target_os = "linux")]
    assert!(
        read_event.is_err(),
        "unexpected event from file reads: {read_event:?}"
    );
    #[cfg(not(target_os = "linux"))]
    let _ = read_event;

    // Creating, modifying, and removing files must still be reported.
    let created = dir.path().join("added.txt");
    std::fs::write(&created, "hello").unwrap();
    std::fs::remove_file(&created).unwrap();

    let deadline = Instant::now() + Duration::from_secs(2);
    let mut saw_create = false;
    let mut saw_remove = false;
    while Instant::now() < deadline && (!saw_create || !saw_remove) {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(event) => {
                if event.paths.iter().any(|p| p.ends_with("added.txt")) {
                    if matches!(event.kind, EventKind::Create(_)) {
                        saw_create = true;
                    }
                    if matches!(event.kind, EventKind::Remove(_)) {
                        saw_remove = true;
                    }
                }
            }
            Err(_) => break,
        }
    }
    assert!(saw_create, "expected create event for added.txt");
    assert!(saw_remove, "expected remove event for added.txt");
}
