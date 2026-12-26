use super::*;

fn backend() -> App {
    let (events, _) = mpsc::unbounded_channel();
    App::new(
        Dirs {
            data: Default::default(),
            cache: Default::default(),
            home: Default::default(),
            downloads: Default::default(),
        },
        events,
    )
}

/// A page can call before its window's builder has returned.
#[test]
fn a_window_that_calls_before_its_view_opened_gets_one_and_a_gone_one_none() {
    let app = tauri::test::mock_app();
    let backend = backend();
    tauri::WebviewWindowBuilder::new(&app, "center", Default::default())
        .build()
        .expect("a window");

    let view = view_of(&backend, app.handle(), "center").expect("a view");
    assert_eq!(view.label(), "center");
    assert!(backend.view("center").is_some());

    assert!(view_of(&backend, app.handle(), "gone").is_none());
    assert!(backend.view("gone").is_none());
}
