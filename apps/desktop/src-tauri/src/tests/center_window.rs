use super::*;
use beep_proto::watched;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tauri::{Listener, Manager};

fn project(name: &str) -> Alone {
    Alone::Project {
        project: name.to_owned(),
    }
}

#[test]
fn a_window_label_reads_back_as_what_it_shows() {
    for alone in [project("site"), project("docs/API ü")] {
        let label = alone.label();
        assert!(
            label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        );
        assert_eq!(Alone::of(&label), Some(alone));
    }

    assert_eq!(Alone::of(LABEL), None);
    assert_eq!(Alone::of("research-1"), None);
    assert_eq!(Alone::of("project-"), None);
    assert_eq!(Alone::of("project-abc"), None);
    assert_eq!(Alone::of("project-zz"), None);
}

#[test]
fn a_project_open_in_a_window_is_focused() {
    let site = project("site").label();
    let open = [LABEL, "bar", site.as_str(), "research-1"];
    assert_eq!(pick(&project("site"), open), Pick::Focus(site));
}

#[test]
fn a_new_window_steps_past_the_other_project_windows() {
    let docs = project("docs").label();
    let app = project("app").label();
    let open = [LABEL, docs.as_str(), "research-1", app.as_str()];
    assert_eq!(
        pick(&project("site"), open),
        Pick::Open {
            label: project("site").label(),
            cascade: 2,
        }
    );
}

#[test]
fn open_detached_windows_leave_out_the_main_bar_and_closing_window() {
    let docs = project("docs").label();
    let site = project("site").label();
    let app = project("app").label();
    let open = [LABEL, "bar", site.as_str(), app.as_str(), docs.as_str()];

    assert_eq!(
        alone_windows(open, None),
        vec![project("app"), project("docs"), project("site")]
    );
    assert_eq!(
        alone_windows(open, Some(docs.as_str())),
        vec![project("app"), project("site")]
    );
}

#[test]
fn a_page_hears_its_window_state_again_only_when_it_changes() {
    let told = OnScreen::default();

    assert!(told.record(LABEL, false));
    assert!(!told.record(LABEL, false));
    assert!(told.record(LABEL, true));
    assert!(told.record("project-61", true), "each window keeps its own");

    told.clear(LABEL);
    assert!(told.record(LABEL, true), "a closed window starts over");
}

#[test]
fn native_work_hears_whether_its_window_shows() {
    let told = OnScreen::default();
    let mut shown = told.watch(LABEL);
    assert!(!hidden(&shown), "a window never told counts as shown");

    told.record(LABEL, false);
    assert!(shown.has_changed().unwrap_or(false));
    assert!(hidden(&shown));

    told.record(LABEL, true);
    assert!(!hidden(&shown));

    told.clear(LABEL);
    assert!(watched::read_and_update(&mut shown, Option::is_some));
    assert!(shown.has_changed().is_err(), "it closes with the window");
}

#[cfg(desktop)]
#[test]
fn minimizing_and_restoring_reach_the_page_from_resizes_and_focus() {
    use tauri::{PhysicalPosition, PhysicalSize};

    let minimized = || false;
    let restored = || true;

    assert_eq!(
        shown_after(&WindowEvent::Resized(PhysicalSize::new(0, 0)), minimized),
        Some((false, Tell::Changed))
    );
    assert_eq!(
        shown_after(&WindowEvent::Moved(PhysicalPosition::new(0, 0)), restored),
        Some((true, Tell::Changed))
    );
    assert_eq!(
        shown_after(&WindowEvent::Focused(false), minimized),
        Some((false, Tell::Changed))
    );
    assert_eq!(
        shown_after(&WindowEvent::Focused(true), || panic!(
            "focus alone means it shows"
        )),
        Some((true, Tell::Always))
    );
    assert_eq!(shown_after(&WindowEvent::Destroyed, restored), None);
}

#[test]
fn macos_windows_keep_their_webview_layers_attached_when_occluded() {
    assert_eq!(
        background_throttling(true),
        Some(BackgroundThrottlingPolicy::Disabled)
    );
    assert_eq!(background_throttling(false), None);

    let config: tauri::Config =
        serde_json::from_str(include_str!("../../tauri.conf.json")).expect("valid tauri.conf.json");
    let bar = config
        .app
        .windows
        .iter()
        .find(|window| window.label == crate::bar::LABEL)
        .expect("bar window config");
    assert_eq!(
        bar.background_throttling,
        Some(BackgroundThrottlingPolicy::Disabled)
    );
}

#[test]
fn a_hidden_window_is_recorded_and_a_repeated_change_dropped() {
    let app = tauri::test::mock_app();
    let (events, _) = tokio::sync::mpsc::unbounded_channel();
    let backend = App::new(
        beep_app::Dirs {
            data: Default::default(),
            cache: Default::default(),
            home: Default::default(),
            downloads: Default::default(),
        },
        events,
    );
    backend.manage(OnScreen::default());
    app.manage(backend.clone());
    let told = Arc::new(AtomicUsize::new(0));
    let heard = told.clone();
    app.listen_any(HIDDEN_EVENT, move |_| {
        heard.fetch_add(1, Ordering::Relaxed);
    });

    tell(app.handle(), LABEL, false, Tell::Changed);
    tell(app.handle(), LABEL, false, Tell::Changed);

    assert!(backend.state::<OnScreen>().is_hidden(LABEL));
    assert_eq!(told.load(Ordering::Relaxed), 1);
}
