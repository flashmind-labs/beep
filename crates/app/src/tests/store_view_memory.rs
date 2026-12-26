use super::*;
use serde_json::json;
use uuid::Uuid;

fn remove(memory: &ViewMemory) {
    if let Some(dir) = memory.path.parent() {
        let _ = fs::remove_dir_all(dir);
    }
}

fn path() -> PathBuf {
    std::env::temp_dir()
        .join(format!("beep-view-memory-{}", Uuid::new_v4()))
        .join("view-memory.json")
}

#[test]
fn saved_entries_reload_and_forget_removes_only_matching_prefix() {
    let path = path();
    let memory = ViewMemory::load(path.clone());
    assert_eq!(
        memory.set("box\nsession".into(), json!({"tabs": []})),
        (true, true)
    );
    assert_eq!(
        memory.set("box\nsession:diff".into(), json!({"scroll": 400})),
        (true, false)
    );
    assert_eq!(
        memory.set("box\nsession:chat-1".into(), json!({"zoom": "right"})),
        (true, false)
    );
    assert_eq!(
        memory.set("box\nsession-other".into(), json!({"tabs": [1]})),
        (true, false)
    );
    memory.write_unsaved();

    let reloaded = ViewMemory::load(path.clone());
    assert_eq!(reloaded.all().len(), 4);

    assert_eq!(reloaded.forget_prefix("box\nsession"), (true, true));
    reloaded.write_unsaved();

    let after = ViewMemory::load(path.clone());
    assert_eq!(after.all().len(), 1);
    assert_eq!(
        after.all().get("box\nsession-other"),
        Some(&json!({"tabs": [1]}))
    );
    remove(&after);
}

#[test]
fn import_missing_preserves_existing_disk_entries() {
    let path = path();
    let memory = ViewMemory::load(path.clone());
    memory.set("box\nsession".into(), json!({"from": "disk"}));
    memory.write_unsaved();

    let mut incoming = BTreeMap::new();
    incoming.insert("box\nsession".into(), json!({"from": "legacy"}));
    incoming.insert("box\nother".into(), json!({"from": "legacy"}));
    let (added, schedule) = memory.import_missing(incoming);
    assert!(schedule);
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].0, "box\nother");
    memory.flush();

    let reloaded = ViewMemory::load(path);
    assert_eq!(
        reloaded.all().get("box\nsession"),
        Some(&json!({"from": "disk"}))
    );
    assert_eq!(
        reloaded.all().get("box\nother"),
        Some(&json!({"from": "legacy"}))
    );
    remove(&reloaded);
}

#[test]
fn broken_file_starts_empty_and_recovers_on_next_write() {
    let path = path();
    let memory = ViewMemory::load(path.clone());
    memory.set("box\nsession".into(), json!({}));
    memory.write_unsaved();

    for broken in [
        &b"{\"format\":1,"[..],
        b"",
        b"\x00\xff",
        b"{\"format\":99,\"entries\":{}}",
    ] {
        fs::write(&path, broken).expect("test file written");
        assert!(ViewMemory::load(path.clone()).all().is_empty());
    }

    let fresh = ViewMemory::load(path.clone());
    fresh.set("box\nsession".into(), json!({"ok": true}));
    fresh.flush();
    assert_eq!(
        ViewMemory::load(path).all().get("box\nsession"),
        Some(&json!({"ok": true}))
    );
    remove(&fresh);
}

#[tokio::test(start_paused = true)]
async fn burst_of_writes_flushes_once_after_debounce() {
    let path = path();
    let memory = Arc::new(ViewMemory::load(path.clone()));
    assert_eq!(
        memory.set("box\nsession".into(), json!({"step": 1})),
        (true, true)
    );
    let writer = tokio::spawn(write_later(memory.clone()));
    tokio::task::yield_now().await;
    tokio::time::advance(WRITE_AFTER / 2).await;

    assert_eq!(
        memory.set("box\nsession".into(), json!({"step": 2})),
        (true, false)
    );
    assert!(!path.exists());

    writer.await.unwrap();
    let saved = ViewMemory::load(path);
    assert_eq!(saved.all().get("box\nsession"), Some(&json!({"step": 2})));
    remove(&saved);
}
