use super::*;

fn sample_desktop() -> serde_json::Value {
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        serde_json::json!({ "index": 1, "name": "Work" })
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        serde_json::json!("7cb551a8-9b50-4050-afa2-af5ff6b57ddd")
    }
}

#[test]
fn restores_only_open_windows_and_keeps_a_closed_windows_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let store = WindowSession::load(path.clone());
    let project = Alone::Project {
        project: "sample".into(),
    };
    let other = Alone::Project {
        project: "other".into(),
    };
    let desk = sample_desktop();
    store.record(
        &project.label(),
        true,
        Some(serde_json::from_value(desk.clone()).unwrap()),
    );
    store.record(&other.label(), true, None);
    store.record(&project.label(), false, None);
    lock(&store.session).quitting = true;
    store.record(&other.label(), false, None);

    let restored = WindowSession::load(path);
    assert_eq!(restored.open_windows(), vec![other]);
    let kept = lock(&restored.session);
    assert_eq!(
        serde_json::to_value(kept.windows[&project.label()].desktop.as_ref()).unwrap(),
        desk
    );
}

#[test]
fn keeps_main_window_desktop_and_skips_reopening_it_only_when_detached_stay_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("windows.json");
    let store = WindowSession::load(path.clone());
    assert!(store.should_open_main());

    let project = Alone::Project {
        project: "sample".into(),
    };
    let desk: desktop::Desktop = serde_json::from_value(sample_desktop()).unwrap();
    store.record(LABEL, true, Some(desk.clone()));
    store.record(&project.label(), true, None);
    assert!(store.should_open_main());

    // Main closed while a detached window stays open: restore only the detached window.
    store.record(LABEL, false, None);
    let restored = WindowSession::load(path.clone());
    assert!(!restored.should_open_main());
    assert_eq!(restored.open_windows(), vec![project.clone()]);
    assert_eq!(
        serde_json::to_value(restored.saved_desktop(LABEL)).unwrap(),
        serde_json::to_value(Some(desk)).unwrap()
    );

    // Every window closed before quitting: launching the app still opens the main window.
    restored.record(&project.label(), false, None);
    let relaunched = WindowSession::load(path);
    assert!(relaunched.should_open_main());
}
