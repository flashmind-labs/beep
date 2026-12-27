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

#[tokio::test(flavor = "multi_thread")]
async fn a_save_that_ends_after_its_page_is_gone_deletes_its_file() {
    let root = tempfile::tempdir().expect("a folder");
    let saves = saves(root.path());
    std::fs::create_dir_all(&saves).expect("made");
    let path = saves.join("a.log");
    std::fs::write(&path, "a line").expect("written");
    let dirs = Dirs {
        data: root.path().join("app"),
        cache: root.path().join("cache"),
        home: root.path().to_owned(),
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
    let login = Login::start(
        &root.path().join("login.sqlite"),
        false,
        Limits::default().clock,
    )
    .expect("a login");
    let backend = Backend {
        app: app.clone(),
        run,
        closed: beep_app::closed,
        looking: watch::channel(Vec::new()).0,
    };
    let to = ToPage {
        app,
        hub: crate::socket::start(backend, login),
        downloads: Downloads::new(saves),
    };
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
