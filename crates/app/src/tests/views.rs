use super::*;
use serde_json::Value;

#[test]
fn failed_views_replace_values_and_successful_null_is_still_a_value() {
    let mut views = Vec::new();
    append::<Value>(
        &mut views,
        "center_home",
        Err(crate::error::DesktopError::BadRequest(
            "temporary source failure".into(),
        )),
    );
    assert_eq!(
        serde_json::to_value(&views[0]).unwrap(),
        json!({
            "command": "center_home", "args": {}, "error": "temporary source failure",
        })
    );
    let recovered = View::new("center_home", json!({}), Value::Null).unwrap();
    assert_eq!(
        serde_json::to_value(recovered).unwrap(),
        json!({
            "command": "center_home", "args": {}, "value": null,
        })
    );
}

#[test]
fn frequent_changes_coalesce_within_gap_while_immediate_changes_run_now() {
    let mut pace = DrawPace::default();
    let start = Instant::now();
    assert_eq!(pace.next(start, SYNC_GAP, true), Pace::Now);
    pace.drawn = Some(start);

    let soon = start + Duration::from_millis(200);
    assert_eq!(pace.next(soon, SYNC_GAP, true), Pace::At(start + SYNC_GAP));
    assert_eq!(pace.next(soon, SYNC_GAP, true), Pace::Waiting);
    assert_eq!(pace.next(soon, SYNC_GAP, false), Pace::Now);

    pace.waiting = false;
    assert_eq!(pace.next(start + SYNC_GAP, SYNC_GAP, true), Pace::Now);
}

#[test]
fn each_topic_draws_on_its_own_and_once_at_a_time() {
    let mut pending = Pending::default();
    pending.topics.extend(["accounts", "home"]);
    assert_eq!(
        pending.due(),
        Due {
            topics: vec!["accounts", "home"],
            projects: false,
        }
    );

    // Home changes while both draw: it waits for its own draw, which goes again.
    pending.topics.insert("home");
    assert_eq!(pending.due(), Due::default());
    assert!(pending.again("home"));
    assert!(!pending.again("home"));

    // Accounts end later and do not draw again; Home can start at once next time.
    assert!(!pending.again("accounts"));
    pending.topics.insert("home");
    assert_eq!(pending.due().topics, ["home"]);
}

#[test]
fn view_tasks_can_start_outside_a_tokio_runtime() {
    assert!(tokio::runtime::Handle::try_current().is_err());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let views = Views::new(
        tokio::sync::watch::channel(Default::default()).1,
        runtime.handle().clone(),
    );
    let (sent, received) = tokio::sync::oneshot::channel();

    views.spawn(async move {
        // Paced draws need the runtime's timer driver as well as its executor.
        tokio::time::sleep_until(tokio::time::Instant::now()).await;
        sent.send(()).unwrap();
    });

    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(5), received)
            .await
            .unwrap()
            .unwrap();
    });
}

#[test]
fn a_project_that_stops_copying_is_pushed_once_more_so_home_shows_how_it_ended() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let views = Views::new(
        tokio::sync::watch::channel(Default::default()).1,
        runtime.handle().clone(),
    );
    let set = |names: &[&str]| {
        names
            .iter()
            .map(|name| name.to_string())
            .collect::<BTreeSet<_>>()
    };

    assert_eq!(
        views.shown_unsettled(set(&["acme/widget"])),
        set(&["acme/widget"])
    );
    assert_eq!(
        views.shown_unsettled(set(&["acme/gadget"])),
        set(&["acme/gadget", "acme/widget"])
    );
    assert_eq!(views.shown_unsettled(set(&[])), set(&["acme/gadget"]));
    assert_eq!(views.shown_unsettled(set(&[])), set(&[]));
}

#[test]
fn listening_does_not_keep_the_app_alive() {
    let root = std::path::PathBuf::from("unused");
    let dirs = crate::Dirs {
        data: root.clone(),
        cache: root.clone(),
        home: root,
    };
    let app = App::new(
        dirs,
        crate::test_mac::facts(),
        tokio::sync::mpsc::unbounded_channel().0,
    );
    let weak = app.downgrade();

    listen(&app);
    drop(app);

    assert!(weak.upgrade().is_none());
}
