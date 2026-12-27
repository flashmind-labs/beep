use super::*;
use crate::{config::Limits, login::Login};
use std::sync::mpsc::sync_channel;

#[test]
fn a_caller_that_waits_hears_that_the_web_cannot_open() {
    let (answer_to, answered) = sync_channel(1);

    let reveal = HostEvent::Reveal {
        view: None,
        path: PathBuf::from("/srv/project"),
        answer: Some(answer_to),
    };
    answer(reveal, None);

    let error = answered
        .try_recv()
        .expect("an answer")
        .expect_err("refused");
    assert!(error.to_string().contains(UNAVAILABLE));
}

/// What hands things to the pages of a server whose data is in `root`.
fn to_page(root: &Path) -> ToPage {
    let dirs = Dirs {
        data: root.join("app"),
        cache: root.join("cache"),
        home: root.to_owned(),
    };
    let facts = HostFacts {
        version: "0.0.0".into(),
        name: std::sync::Arc::new(|| "build-box".into()),
        autostart: Box::new(|| false),
        permissions: Default::default,
        downloads: Box::new(|| None),
        looking_at: Box::new(Vec::new),
    };
    let app = App::new(dirs, facts, mpsc::unbounded_channel().0);
    let login =
        Login::start(&root.join("login.sqlite"), false, Limits::default().clock).expect("a login");
    let backend = Backend {
        app: app.clone(),
        run,
        closed: beep_app::closed,
        looking: watch::channel(Vec::new()).0,
    };
    ToPage {
        app,
        hub: crate::socket::start(backend, login),
        downloads: Downloads::new(saves(root)),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_save_that_ends_after_its_page_is_gone_deletes_its_file() {
    let root = tempfile::tempdir().expect("a folder");
    let saves = saves(root.path());
    std::fs::create_dir_all(&saves).expect("made");
    let path = saves.join("a.log");
    std::fs::write(&path, "a line").expect("written");
    let to = to_page(root.path());
    let (answer_to, answered) = sync_channel(1);
    let open = HostEvent::Open {
        view: Some("web-gone".into()),
        target: OpenTarget::File(path.clone()),
        answer: Some(answer_to),
    };

    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let _runtime = runtime.enter();
        answer(open, Some(&to));
    })
    .await
    .expect("answered");

    answered.recv().expect("an answer").expect_err("no page");
    assert!(!path.exists());
}

#[test]
fn the_log_takes_thirty_page_errors_a_minute_each_on_one_line_of_2_kib() {
    let mut errors = PageErrors {
        since: None,
        lines: 0,
    };
    let start = Instant::now();

    let stack = format!("Error: a\n    at b\r\n{}", "é".repeat(4000));
    let line = errors.take(&stack, start).expect("the first");
    assert!(line.starts_with("Error: a     at b  é"));
    assert!(line.len() <= PAGE_LINE && line.len() > PAGE_LINE - 2);

    for _ in 1..PAGE_LINES {
        assert!(errors.take("more", start).is_some());
    }
    assert!(
        errors
            .take("over", start + Duration::from_secs(59))
            .is_none()
    );
    assert!(
        errors
            .take("next", start + Duration::from_secs(60))
            .is_some()
    );
}

#[tokio::test]
async fn every_page_hears_how_many_questions_wait() {
    let root = tempfile::tempdir().expect("a folder");
    let to = to_page(root.path());
    let (heard_to, heard) = sync_channel(1);
    to.app.listen("web-waiting", move |count| {
        heard_to.send(count.clone()).expect("the test listens");
    });

    answer(HostEvent::Waiting(Vec::new()), Some(&to));

    assert_eq!(heard.try_recv().expect("told"), serde_json::json!(0));
}
