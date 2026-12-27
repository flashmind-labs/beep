use super::*;
use crate::Dirs;
use crate::agents::{
    kept_transcripts::SessionKey,
    outbox::{Draft, Kind, Outbox},
};
use crate::store::ui_storage::UiStorage;
use std::{path::PathBuf, time::Duration};
use tokio::sync::mpsc;

fn bare_app(root: PathBuf) -> App {
    let dirs = Dirs {
        data: root.join("data"),
        cache: root.join("cache"),
        home: root,
    };

    App::new(dirs, crate::test_mac::facts(), mpsc::unbounded_channel().0)
}

#[tokio::test]
async fn a_stop_that_hangs_still_writes_what_is_kept() {
    let dir = tempfile::tempdir().expect("a folder");
    let file = dir.path().join("ui-storage.json");
    let storage = UiStorage::load(file.clone());
    storage.set("skin".into(), "calm".into());

    stop_within(Duration::from_millis(10), std::future::pending(), || {
        storage.flush();
    })
    .await;

    assert_eq!(UiStorage::load(file).all()["skin"], "calm");
}

/// A window's page reads a message's files; the page goes before it hands them over.
#[tokio::test]
async fn a_window_that_closes_or_reloads_fails_what_it_was_reading() {
    for gone in [closed as fn(&App, &str), reloaded] {
        let dir = tempfile::tempdir().expect("a folder");
        let app = bare_app(dir.path().to_owned());
        let outbox = Arc::new(Outbox::load(
            dir.path().join("outbox"),
            dir.path().join("cache"),
            tokio::runtime::Handle::current(),
        ));
        app.manage(outbox.clone());
        let session = SessionKey {
            machine_id: "build-box".into(),
            agent: "claude".into(),
            session: "s1".into(),
        };
        outbox.with(|held| {
            held.push(
                &session,
                Draft {
                    how: Kind::Prompt,
                    text: "look".into(),
                    images: Vec::new(),
                    files: Vec::new(),
                    root: String::new(),
                    mentions: Vec::new(),
                    resume: None,
                    seen: None,
                    reading: Some("read-1".into()),
                    window: "a".into(),
                },
            )
        });
        let state = || outbox.with(|held| held.listed(&session)).rows[0].state;

        gone(&app, "b");
        assert_eq!(state(), "reading");
        gone(&app, "a");
        assert_eq!(state(), "failed");
    }
}
