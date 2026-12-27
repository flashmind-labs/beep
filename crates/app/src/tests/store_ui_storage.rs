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
