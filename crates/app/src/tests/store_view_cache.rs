use super::*;
use serde_json::json;
use std::sync::LazyLock;
use tokio::runtime::Runtime;
use uuid::Uuid;

/// A cache whose writer the test runs itself.
fn load(path: PathBuf, app: &str) -> ViewCache {
    static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime")
    });

    ViewCache::load(path, app, RUNTIME.handle().clone())
}

/// Removes the directory of `cache`'s file.
fn remove(cache: &ViewCache) {
    if let Some(dir) = cache.path.parent() {
        let _ = fs::remove_dir_all(dir);
    }
}

/// A path in a fresh directory of its own.
fn path() -> PathBuf {
    std::env::temp_dir()
        .join(format!("beep-views-{}", Uuid::new_v4()))
        .join("views.json")
}

#[test]
fn saved_views_come_back() {
    let path = path();
    let cache = load(path.clone(), "1.0.0");
    assert!(cache.put(View::Home, json!({"machines": []})));
    cache.write_unsaved();
    assert!(cache.put(View::Top, json!(["org/repo"])));
    cache.write_unsaved();

    let again = load(path.clone(), "1.0.0");
    assert_eq!(again.get(View::Home), Some(json!({"machines": []})));
    assert_eq!(again.get(View::Top), Some(json!(["org/repo"])));
    assert_eq!(again.get(View::Groups), None);
    remove(&again);
}

#[test]
fn an_unchanged_view_is_not_written_again() {
    let cache = load(path(), "1.0.0");
    assert!(cache.put(View::Sync, json!([])));
    // A writer is due and has not run: it will write this one too.
    assert!(!cache.put(View::Top, json!([])));
    cache.write_unsaved();
    assert!(!cache.put(View::Sync, json!([])));
    assert!(cache.put(View::Sync, json!([1])));
    cache.write_unsaved();
    remove(&cache);
}

#[test]
fn another_version_keeps_only_local_search_lists() {
    let path = path();
    let cache = load(path.clone(), "1.0.0");
    cache.put(View::Home, json!({}));
    cache.put(View::Palette, json!({"projects": []}));
    cache.put(View::AgentSessions, json!([]));
    cache.write_unsaved();
    let upgraded = load(path.clone(), "1.0.1");
    assert_eq!(upgraded.get(View::Home), None);
    assert_eq!(upgraded.get(View::Palette), Some(json!({"projects": []})));
    assert_eq!(upgraded.get(View::AgentSessions), Some(json!([])));

    let old = json!({"format": FORMAT + 1, "app": "1.0.0", "views": {"home": {}}});
    fs::write(&path, old.to_string()).expect("the file is written");
    assert!(load(path.clone(), "1.0.0").views().is_empty());
    remove(&cache);
}

#[test]
fn a_broken_file_is_dropped() {
    let path = path();
    let cache = load(path.clone(), "1.0.0");
    cache.put(View::Home, json!({}));
    cache.write_unsaved();

    for broken in [&b"{\"format\":1,"[..], b"", b"\x00\xff", b"{\"views\":{}}"] {
        fs::write(&path, broken).expect("the file is written");
        assert!(load(path.clone(), "1.0.0").views().is_empty());
    }
    // One naming a view this version does not know.
    let unknown = json!({"format": FORMAT, "app": "1.0.0", "views": {"later": {}}});
    fs::write(&path, unknown.to_string()).expect("the file is written");
    assert!(load(path.clone(), "1.0.0").views().is_empty());
    // Writing again replaces it.
    let fresh = load(path.clone(), "1.0.0");
    fresh.put(View::Home, json!({"a": 1}));
    fresh.write_unsaved();
    assert_eq!(
        load(path.clone(), "1.0.0").get(View::Home),
        Some(json!({"a": 1}))
    );
    remove(&fresh);
}

#[tokio::test(start_paused = true)]
async fn a_burst_of_changes_is_written_once_after_the_wait() {
    let path = path();
    let cache = Arc::new(load(path.clone(), "1.0.0"));
    assert!(cache.put(View::Home, json!({"machines": [1]})));
    let writer = tokio::spawn(write_later(cache.clone()));
    tokio::task::yield_now().await;
    tokio::time::advance(WRITE_AFTER / 2).await;

    assert!(!cache.put(View::Home, json!({"machines": [2]})));
    assert!(!path.exists());

    writer.await.unwrap();
    let saved = load(path.clone(), "1.0.0");
    assert_eq!(saved.get(View::Home), Some(json!({"machines": [2]})));
    assert!(cache.put(View::Home, json!({"machines": [3]})));
    remove(&cache);
}

#[test]
fn quitting_writes_what_waits_and_nothing_when_all_is_written() {
    let path = path();
    let cache = load(path.clone(), "1.0.0");
    cache.flush();
    assert!(!path.exists());

    assert!(cache.put(View::Sync, json!([1])));
    cache.flush();
    let saved = load(path.clone(), "1.0.0");
    assert_eq!(saved.get(View::Sync), Some(json!([1])));
    remove(&cache);
}

/// A host's sync command may run on a thread with no runtime.
#[test]
fn a_view_kept_from_a_plain_thread_is_written_on_the_hosts_runtime() {
    let path = path();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("a runtime");
    let cache = Arc::new(ViewCache::load(
        path.clone(),
        "1.0.0",
        runtime.handle().clone(),
    ));

    cache_view(&cache, View::Home, &json!(1));
    runtime.block_on(async { tokio::time::sleep(WRITE_AFTER * 2).await });

    let saved = load(path, "1.0.0");
    assert_eq!(saved.get(View::Home), Some(json!(1)));
    remove(&saved);
}
