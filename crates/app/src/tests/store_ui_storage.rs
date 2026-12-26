use super::*;
use uuid::Uuid;

fn cleanup(storage: &UiStorage) {
    if let Some(dir) = storage.path.parent() {
        let _ = fs::remove_dir_all(dir);
    }
}

fn path() -> PathBuf {
    std::env::temp_dir()
        .join(format!("beep-ui-storage-{}", Uuid::new_v4()))
        .join("ui-storage.json")
}

#[test]
fn set_remove_and_reload_persist_on_disk() {
    let path = path();
    let storage = UiStorage::load(path.clone());
    assert_eq!(
        storage.set("beep.sideHidden".into(), "1".into()),
        (true, true)
    );
    assert_eq!(
        storage.set("beep.skin".into(), "nord".into()),
        (true, false)
    );
    // Setting the same value again is a no-op.
    assert_eq!(
        storage.set("beep.skin".into(), "nord".into()),
        (false, false)
    );
    storage.write_unsaved();

    let reloaded = UiStorage::load(path.clone());
    assert_eq!(
        reloaded.all().get("beep.sideHidden").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        reloaded.all().get("beep.skin").map(String::as_str),
        Some("nord")
    );

    assert_eq!(reloaded.remove("beep.sideHidden"), (true, true));
    assert_eq!(reloaded.remove("beep.missing"), (false, false));
    reloaded.write_unsaved();

    let after = UiStorage::load(path);
    assert_eq!(after.all().get("beep.sideHidden"), None);
    assert_eq!(
        after.all().get("beep.skin").map(String::as_str),
        Some("nord")
    );
    cleanup(&after);
}

#[test]
fn import_missing_preserves_existing_disk_entries() {
    let path = path();
    let storage = UiStorage::load(path.clone());
    storage.set("beep.skin".into(), "tokyo".into());
    storage.write_unsaved();

    let mut incoming = BTreeMap::new();
    incoming.insert("beep.skin".into(), "legacy".into());
    incoming.insert("beep.sideHidden".into(), "1".into());
    let (added, schedule) = storage.import_missing(incoming);
    assert!(schedule);
    assert_eq!(added, vec![("beep.sideHidden".into(), "1".into())]);
    storage.flush();

    let reloaded = UiStorage::load(path);
    assert_eq!(
        reloaded.all().get("beep.skin").map(String::as_str),
        Some("tokyo")
    );
    assert_eq!(
        reloaded.all().get("beep.sideHidden").map(String::as_str),
        Some("1")
    );
    cleanup(&reloaded);
}

#[test]
fn init_script_escapes_script_breakers() {
    let path = path();
    let storage = UiStorage::load(path);
    storage.set("k".into(), "</script>\u{2028}\u{2029}".into());
    let script = storage.init_script();
    assert!(script.starts_with("if (window === window.top) window.__BEEP_UI_STORAGE__ = "));
    assert!(!script.contains("</script>"));
    assert!(!script.contains('\u{2028}'));
    assert!(!script.contains('\u{2029}'));
    assert!(script.contains("\\u003c/script>"));
    cleanup(&storage);
}

#[test]
fn broken_file_starts_empty_and_recovers_on_next_write() {
    let path = path();
    let storage = UiStorage::load(path.clone());
    storage.set("beep.skin".into(), "nord".into());
    storage.write_unsaved();

    for broken in [
        &b"{\"format\":1,"[..],
        b"",
        b"\x00\xff",
        b"{\"format\":99,\"entries\":{}}",
    ] {
        fs::write(&path, broken).expect("test file written");
        assert!(UiStorage::load(path.clone()).all().is_empty());
    }

    let fresh = UiStorage::load(path.clone());
    fresh.set("beep.skin".into(), "paper".into());
    fresh.flush();
    assert_eq!(
        UiStorage::load(path)
            .all()
            .get("beep.skin")
            .map(String::as_str),
        Some("paper")
    );
    cleanup(&fresh);
}

#[tokio::test(start_paused = true)]
async fn burst_of_writes_flushes_once_after_debounce() {
    let path = path();
    let storage = Arc::new(UiStorage::load(path.clone()));
    assert_eq!(storage.set("beep.skin".into(), "nord".into()), (true, true));
    let writer = tokio::spawn(write_later(storage.clone()));
    tokio::task::yield_now().await;
    tokio::time::advance(WRITE_AFTER / 2).await;

    assert_eq!(
        storage.set("beep.skin".into(), "paper".into()),
        (true, false)
    );
    assert!(!path.exists());

    writer.await.unwrap();
    let saved = UiStorage::load(path);
    assert_eq!(
        saved.all().get("beep.skin").map(String::as_str),
        Some("paper")
    );
    cleanup(&saved);
}

#[tokio::test]
async fn the_app_hears_once_of_a_change_the_other_windows_are_told_of() {
    use crate::{App, Dirs, Sink};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let path = path();
    let storage = Arc::new(UiStorage::load(path.clone()));
    let dirs = Dirs {
        data: Default::default(),
        cache: Default::default(),
        home: Default::default(),
    };
    let app = App::new(
        dirs,
        crate::test_mac::facts(),
        tokio::sync::mpsc::unbounded_channel().0,
    );
    app.manage(storage);
    let sent = Arc::new(AtomicUsize::new(0));
    let [sender, ..] = ["a", "b", "c"].map(|label| {
        let sent = sent.clone();
        app.open_view(
            label,
            Sink {
                emit: Box::new(move |_, _| {
                    sent.fetch_add(1, Ordering::Relaxed);
                    true
                }),
                visible: Box::new(|| true),
            },
        )
    });
    let heard = Arc::new(AtomicUsize::new(0));
    let count = heard.clone();
    app.listen(CHANGED_EVENT, move |_| {
        count.fetch_add(1, Ordering::Relaxed);
    });

    let key = "beep.skin".to_owned();
    ui_storage_set(app.clone(), sender, app.state(), key, "nord".to_owned()).expect("set");

    assert_eq!(sent.load(Ordering::Relaxed), 2);
    assert_eq!(heard.load(Ordering::Relaxed), 1);
    cleanup(&app.state::<Arc<UiStorage>>());
}
