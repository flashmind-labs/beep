use super::*;

/// The runtime a test's store spawns on, whether or not the test has one of its own.
fn runtime() -> tokio::runtime::Handle {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().expect("a runtime"));

    RUNTIME.handle().clone()
}
use crate::agents::kept_folder::{IMAGES, image_file};
use std::collections::VecDeque;
use std::fs;

fn key(session: &str) -> SessionKey {
    SessionKey {
        machine_id: "build-box".into(),
        agent: "claude".into(),
        session: session.into(),
    }
}

fn outbox() -> (tempfile::TempDir, PathBuf, Outbox) {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let kept = dir.path().join("outbox");
    let outbox = Outbox::load(kept.clone(), dir.path().join("cache"), runtime());
    (dir, kept, outbox)
}

fn draft(text: &str) -> Draft {
    Draft {
        how: Kind::Steer,
        text: text.into(),
        images: Vec::new(),
        files: Vec::new(),
        root: String::new(),
        mentions: Vec::new(),
        resume: None,
        seen: None,
        reading: None,
        window: "tab-1".into(),
    }
}

/// A message to a session that ended.
fn resuming(text: &str) -> Draft {
    Draft {
        resume: Some(Resume::default()),
        ..draft(text)
    }
}

/// A message with files to upload first.
fn with_files(text: &str, names: &[&str]) -> Draft {
    Draft {
        root: "/srv/project".into(),
        files: names.iter().map(|name| image(name).into()).collect(),
        mentions: vec!["src/lib.rs".into()],
        ..draft(text)
    }
}

fn image(name: &str) -> PastedImage {
    PastedImage {
        name: name.into(),
        mime: "image/png".into(),
        data: "aGVsbG8=".into(),
    }
}

fn push(outbox: &Outbox, session: &str, text: &str) -> u64 {
    outbox.with(|held| held.push(&key(session), draft(text))).0
}

fn texts(outbox: &Outbox, session: &str) -> Vec<String> {
    outbox.read(|held| {
        held.rows(&key(session))
            .into_iter()
            .map(|row| row.text)
            .collect()
    })
}

/// The rows of a session that are still the outbox's to send: not the sent ones, which stay until
/// the session lists them.
fn unsent(outbox: &Outbox, session: &str) -> Vec<Row> {
    outbox.read(|held| {
        held.rows(&key(session))
            .into_iter()
            .filter(|row| row.state != "sent")
            .collect()
    })
}

/// What the fake machine answers, one per call, and what it was sent.
#[derive(Default)]
struct Fake {
    sends: VecDeque<Result<Vec<String>>>,
    uploads: VecDeque<Result<()>>,
    resumes: VecDeque<Result<()>>,
    resumed_session: Option<&'static str>,
    /// How many times the session was resumed, and the sessions messages went to.
    resumed: usize,
    went_to: Vec<SessionId>,
    configured: Vec<String>,
    orders: VecDeque<Result<()>>,
    checks: VecDeque<Result<bool>>,
    sent: Vec<String>,
    ordered: Vec<OrderKind>,
    /// The sessions the orders went to.
    ordered_on: Vec<SessionId>,
    events: Vec<String>,
    checked: Vec<String>,
    waits: usize,
    changes: Vec<Changed>,
    started: Option<oneshot::Sender<()>>,
    release: Option<oneshot::Receiver<()>>,
    resume_started: Option<oneshot::Sender<()>>,
    resume_release: Option<oneshot::Receiver<()>>,
    configure_started: Option<oneshot::Sender<()>>,
    configure_release: Option<oneshot::Receiver<()>>,
    lanes: Vec<SessionKey>,
}

impl Link for Fake {
    async fn resume(&mut self, _: &Message) -> Result<Resumed> {
        if let Some(started) = self.resume_started.take() {
            let _ = started.send(());
        }
        if let Some(release) = self.resume_release.take() {
            let _ = release.await;
        }
        self.resumes.pop_front().unwrap_or(Ok(()))?;
        self.resumed += 1;
        self.events.push("resume".into());
        Ok(Resumed {
            session: self.resumed_session.unwrap_or("s2").into(),
            row: None,
        })
    }

    async fn configure(&mut self, message: &Message, pick: &Pick) -> Result<()> {
        if let Some(started) = self.configure_started.take() {
            let _ = started.send(());
        }
        if let Some(release) = self.configure_release.take() {
            let _ = release.await;
        }
        self.configured.push(format!("{:?}", pick.effort));
        self.events.push(format!("configure:{}", message.session));
        Ok(())
    }

    async fn upload(&mut self, message: &Message) -> Result<Vec<String>> {
        if let Some(started) = self.started.take() {
            let _ = started.send(());
        }
        if let Some(release) = self.release.take() {
            let _ = release.await;
        }
        self.uploads.pop_front().unwrap_or(Ok(()))?;
        let names: Vec<String> = message.files.iter().map(|f| f.name.clone()).collect();
        self.events.push(format!("up:{}", names.join(",")));
        Ok(names.iter().map(|name| format!("/cache/{name}")).collect())
    }

    async fn send(&mut self, message: &Message) -> Result<Vec<String>> {
        let answer = self.sends.pop_front().unwrap_or(Ok(Vec::new()));

        if answer.is_ok() {
            self.went_to.push(message.session.clone());
            self.sent.push(message.text.clone());
            self.events.push(format!("msg:{}", message.text));
        }

        answer
    }

    async fn order(&mut self, order: &Order) -> Result<()> {
        let answer = self.orders.pop_front().unwrap_or(Ok(()));

        if answer.is_ok() {
            self.ordered.push(order.kind.clone());
            self.ordered_on.push(order.key.session.clone());
            self.events.push(format!("ord:{:?}", order.kind));
        }

        answer
    }

    async fn took(&mut self, message: &Message) -> Result<bool> {
        self.checked.push(message.text.clone());
        self.checks.pop_front().unwrap_or(Ok(false))
    }

    async fn reachable(&mut self) {
        self.waits += 1;
    }

    fn changed(&mut self, changed: Changed) {
        self.changes.push(changed);
    }

    fn urgent(&mut self, key: &SessionKey) {
        self.lanes.push(key.clone());
    }
}

#[tokio::test]
async fn messages_go_in_the_order_typed_after_the_machine_comes_back() {
    let (_dir, _, outbox) = outbox();
    push(&outbox, "s1", "first");
    push(&outbox, "s1", "second");
    let mut link = Fake {
        sends: VecDeque::from([Err(DesktopError::Offline("build-box".into()))]),
        ..Fake::default()
    };

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(link.sent, ["first", "second"]);
    assert_eq!(link.waits, 1);
    assert!(unsent(&outbox, "s1").is_empty());
    let sent: Vec<&str> = link
        .changes
        .iter()
        .flat_map(|c| c.sent.iter().map(|row| row.text.as_str()))
        .collect();
    assert_eq!(sent, ["first", "second"]);
}

#[tokio::test]
async fn a_send_the_link_dropped_on_is_read_before_it_goes_again() {
    let (_dir, _, outbox) = outbox();
    push(&outbox, "s1", "first");
    push(&outbox, "s1", "second");
    let mut link = Fake {
        sends: VecDeque::from([Err(DesktopError::Unsure("build-box".into()))]),
        checks: VecDeque::from([Ok(true)]),
        ..Fake::default()
    };

    flush(&outbox, &key("s1"), &mut link).await;

    // The machine had "first": only "second" goes again.
    assert_eq!(link.checked, ["first"]);
    assert_eq!(link.sent, ["second"]);
}

#[tokio::test]
async fn a_refused_message_keeps_its_reason_and_the_next_goes() {
    let (_dir, _, outbox) = outbox();
    push(&outbox, "s1", "first");
    push(&outbox, "s1", "second");
    let mut link = Fake {
        sends: VecDeque::from([Err(DesktopError::BadRequest("refused".into()))]),
        ..Fake::default()
    };

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(link.sent, ["second"]);
    let rows = unsent(&outbox, "s1");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].state, rows[0].reason.as_deref()),
        ("failed", Some("refused"))
    );
}

#[tokio::test]
async fn a_message_is_shown_at_once_and_its_image_keys_come_with_the_sent_row() {
    let (_dir, _, outbox) = outbox();
    push(&outbox, "s1", "first");
    // No window waits on a first try: the row shows from the start.
    assert_eq!(texts(&outbox, "s1"), ["first"]);
    let mut link = Fake {
        sends: VecDeque::from([Ok(vec!["k1".into()])]),
        ..Fake::default()
    };

    flush(&outbox, &key("s1"), &mut link).await;

    let sent: Vec<&Row> = link.changes.iter().flat_map(|c| &c.sent).collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].keys, ["k1"]);
}

#[tokio::test]
async fn a_sent_message_stays_as_a_sent_row_until_a_push_of_its_session_lists_it() {
    let (_dir, _, outbox) = outbox();
    push(&outbox, "s1", "first");
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    let rows = outbox.read(|held| held.rows(&key("s1")));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, "sent");
    assert_eq!(link.changes.last().map(|c| c.rows.len()), Some(1));

    // A push from before the machine took it, and one of another session, list nothing.
    assert!(
        outbox
            .with(|held| held.settled(&key("s1"), &log(&[], 0, &[user("older")])))
            .is_none()
    );
    let queued = ["first".to_string()];
    assert!(
        outbox
            .with(|held| held.settled(&key("s2"), &log(&queued, 0, &[])))
            .is_none()
    );
    assert_eq!(texts(&outbox, "s1"), ["first"]);

    // The session's queue lists it: the row goes, in a change the windows hear.
    let changed = outbox
        .with(|held| held.settled(&key("s1"), &log(&queued, 0, &[])))
        .expect("the row goes");
    assert!(changed.rows.is_empty());
    assert!(texts(&outbox, "s1").is_empty());
}

#[tokio::test]
async fn two_messages_sent_without_what_the_window_saw_both_settle_from_the_last_push() {
    let (_dir, _, outbox) = outbox();
    // A follow's push, before either message.
    outbox.with(|held| held.settled(&key("s1"), &log(&[], 0, &[user("older")])));
    push(&outbox, "s1", "one");
    push(&outbox, "s1", "two");
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    outbox
        .with(|held| {
            held.settled(
                &key("s1"),
                &log(&[], 0, &[user("older"), user("one"), user("two")]),
            )
        })
        .expect("the rows go");
    assert!(texts(&outbox, "s1").is_empty());
}

#[tokio::test]
async fn messages_sent_to_a_session_never_followed_settle_each_among_the_newest_entries() {
    let (_dir, _, outbox) = outbox();
    push(&outbox, "s1", "one");
    push(&outbox, "s1", "two");
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    // An older "one" is not the sent one, but both sit within the newest two entries.
    outbox
        .with(|held| held.settled(&key("s1"), &log(&[], 0, &[user("one"), user("two")])))
        .expect("the rows go");
    assert!(texts(&outbox, "s1").is_empty());
}

#[tokio::test]
async fn a_sent_message_a_push_listed_in_the_log_goes_too_and_stop_all_takes_back_the_rest() {
    let (_dir, _, outbox) = outbox();
    push(&outbox, "s1", "one");
    push(&outbox, "s1", "two");
    push(&outbox, "s1", "three");
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(texts(&outbox, "s1"), ["one", "two", "three"]);
    // Delivered already: it is in the log, not in the queue.
    outbox
        .with(|held| held.settled(&key("s1"), &log(&[], 0, &[user("two")])))
        .expect("the row goes");
    assert_eq!(texts(&outbox, "s1"), ["one", "three"]);

    let (taken, changed) = outbox.with(|held| held.drain(&key("s1")));
    let taken: Vec<&str> = taken.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(taken, ["one", "three"]);
    assert!(changed.rows.is_empty());
}

#[tokio::test]
async fn sent_rows_go_when_the_machine_drops_its_steers() {
    let (_dir, _, outbox) = outbox();
    push(&outbox, "s1", "one");
    push(&outbox, "s2", "other");
    let mut link = Fake::default();
    flush(&outbox, &key("s1"), &mut link).await;
    flush(&outbox, &key("s2"), &mut link).await;

    let changed = outbox
        .with(|held| held.dropped(&key("s1")))
        .expect("the row goes");

    assert!(changed.rows.is_empty());
    assert_eq!(texts(&outbox, "s2"), ["other"]);
    assert!(outbox.with(|held| held.dropped(&key("s1"))).is_none());
}

#[tokio::test]
async fn a_plain_stop_takes_the_sent_prompts_off_the_list_but_not_the_steers() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    outbox.with(|held| {
        held.push(
            &s1,
            Draft {
                how: Kind::Prompt,
                ..draft("queued prompt")
            },
        );
        held.push(&s1, draft("steer"));
    });
    let mut link = Fake::default();
    flush(&outbox, &s1, &mut link).await;
    assert_eq!(texts(&outbox, "s1"), ["queued prompt", "steer"]);

    outbox.with(|held| held.push_order(&s1, OrderKind::Cancel, Instant::now(), None));
    flush(&outbox, &s1, &mut link).await;

    assert_eq!(link.ordered, [OrderKind::Cancel]);
    assert_eq!(texts(&outbox, "s1"), ["steer"]);
}

#[tokio::test]
async fn a_message_the_session_already_showed_leaves_no_sent_row_behind() {
    let (_dir, _, outbox) = outbox();
    let id = push(&outbox, "s1", "one");
    outbox.with(|held| held.begin(&key("s1")));

    outbox.with(|held| held.found(id)).expect("it goes");

    assert!(texts(&outbox, "s1").is_empty());
}

#[test]
fn a_user_entry_the_node_stored_without_the_pictures_is_still_the_message() {
    let message = kept("look", &["image.jpg"], Some(Seen::default()));

    assert!(holds(&log(&[], 0, &[user("look")]), &message));
    assert!(!holds(&log(&[], 0, &[user("looks")]), &message));
}

fn reading(text: &str, token: &str) -> Draft {
    Draft {
        reading: Some(token.into()),
        ..draft(text)
    }
}

fn read(text: &str, names: &[&str]) -> Read {
    Read {
        text: text.into(),
        images: Vec::new(),
        files: names.iter().map(|name| image(name)).collect(),
        mentions: Vec::new(),
        root: "/srv/project".into(),
    }
}

#[tokio::test]
async fn a_message_whose_files_are_read_is_kept_at_once_and_holds_back_those_behind_it() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), reading("with files", "t1")));
    push(&outbox, "s1", "plain");
    assert_eq!(texts(&outbox, "s1"), ["with files", "plain"]);
    let rows = outbox.read(|held| held.rows(&key("s1")));
    assert_eq!(rows[0].state, "reading");
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    assert!(
        link.sent.is_empty(),
        "nothing goes before the files are read"
    );

    let (changed, _, flusher) = outbox
        .with(|held| held.attach("tab-1", "t1", read("with files", &["a.txt"])))
        .expect("attached");
    assert!(flusher);
    assert_eq!(changed.rows[0].state, "waiting");
    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(
        link.events,
        ["up:a.txt", "msg:with files\n\n@/cache/a.txt", "msg:plain"]
    );
}

#[test]
fn a_message_taken_while_its_files_are_read_cannot_be_completed_and_a_cancel_removes_it() {
    let (_dir, _, outbox) = outbox();
    let (id, _) = outbox.with(|held| held.push(&key("s1"), reading("a", "t1")));
    outbox.with(|held| held.push(&key("s1"), reading("b", "t2")));
    outbox.with(|held| held.take(id)).expect("taken");

    assert!(
        outbox
            .with(|held| held.attach("tab-1", "t1", read("a", &[])))
            .is_none()
    );
    assert!(outbox.with(|held| held.cancel("tab-1", "t2")).is_some());
    assert!(texts(&outbox, "s1").is_empty());
}

#[test]
fn a_message_still_reading_when_beep_quit_fails_with_its_words_kept() {
    let (dir, kept, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), reading("my words", "t1")));
    outbox.sync();
    drop(outbox);

    let again = Outbox::load(kept, dir.path().join("cache"), runtime());

    let rows = again.read(|held| held.rows(&key("s1")));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, "failed");
    assert_eq!(rows[0].text, "my words");
}

#[tokio::test]
async fn a_window_that_closes_while_it_reads_files_fails_its_message_and_lets_the_next_go() {
    let (_dir, _, outbox) = outbox();
    let (id, _) = outbox.with(|held| held.push(&key("s1"), reading("with files", "t1")));
    push(&outbox, "s1", "plain");
    let other = Draft {
        window: "tab-2".into(),
        ..reading("theirs", "t1")
    };
    outbox.with(|held| held.push(&key("s2"), other));
    let mut link = Fake::default();
    flush(&outbox, &key("s1"), &mut link).await;

    let failed = outbox.with(|held| held.closed("tab-1"));

    let [(session, changed, flusher)] = failed.as_slice() else {
        panic!("one session changed: {}", failed.len());
    };
    assert_eq!((session, *flusher), (&key("s1"), true));
    assert_eq!(changed.rows[0].state, "failed");
    assert_eq!(changed.rows[0].reason.as_deref(), Some(READING_CLOSED));
    let theirs = outbox.read(|held| held.rows(&key("s2")));
    assert_eq!(theirs[0].state, "reading");
    flush(&outbox, &key("s1"), &mut link).await;
    assert_eq!(link.events, ["msg:plain"]);
    let (message, _) = outbox.with(|held| held.take(id)).expect("taken back");
    assert_eq!(message.taken().text, "with files");
}

/// Each window counts its own tokens.
#[test]
fn a_window_completes_and_cancels_only_its_own_message() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), reading("mine", "t1")));
    let other = Draft {
        window: "tab-2".into(),
        ..reading("theirs", "t1")
    };
    outbox.with(|held| held.push(&key("s1"), other));

    let attached = outbox
        .with(|held| held.attach("tab-2", "t1", read("theirs", &[])))
        .expect("attached");

    let states: Vec<_> = attached.0.rows.iter().map(|row| row.state).collect();
    assert_eq!(states, ["reading", "waiting"]);
    assert!(outbox.with(|held| held.cancel("tab-2", "t1")).is_none());
    assert!(outbox.with(|held| held.cancel("tab-1", "t1")).is_some());
    assert_eq!(texts(&outbox, "s1"), ["theirs"]);
}

/// The pictures a window was reading are lost with it, and a message of pictures alone has
/// nothing to give back.
#[test]
fn a_row_with_no_words_goes_with_the_window_or_the_app_that_read_it() {
    let (dir, kept, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), reading("", "t1")));
    outbox.with(|held| held.push(&key("s1"), reading("words", "t2")));

    let failed = outbox.with(|held| held.closed("tab-1"));

    let rows = &failed.last().expect("changed").1.rows;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].text, "words");
    assert!(
        rows[0]
            .reason
            .as_deref()
            .is_some_and(|why| why.contains("pictures"))
    );

    outbox.with(|held| held.push(&key("s2"), reading("", "t3")));
    outbox.sync();
    drop(outbox);
    let again = Outbox::load(kept, dir.path().join("cache"), runtime());

    assert!(again.read(|held| held.rows(&key("s2"))).is_empty());
    let rows = again.read(|held| held.rows(&key("s1")));
    assert_eq!(rows.len(), 1);
    assert!(READING_LOST.contains("pictures"));
}

#[tokio::test]
async fn a_resume_with_no_words_resumes_and_applies_the_pick_and_sends_nothing() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), resuming("")));
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(link.resumed, 1);
    assert!(link.sent.is_empty());
    assert!(outbox.read(|held| held.rows(&key("s2"))).is_empty());
    assert!(texts(&outbox, "s1").is_empty());
    assert!(outbox.read(|held| held.rows(&key("s1"))).is_empty());
}

#[test]
fn a_new_message_waits_behind_one_not_sent_and_one_flusher_runs() {
    let (_dir, _, outbox) = outbox();
    let (_, first) = outbox.with(|held| held.push(&key("s1"), draft("a")));
    let (_, second) = outbox.with(|held| held.push(&key("s1"), draft("b")));
    let (_, other) = outbox.with(|held| held.push(&key("s2"), draft("c")));
    assert!(first);
    assert!(!second);
    assert!(other);

    let begun = outbox
        .with(|held| held.begin(&key("s1")))
        .expect("a message to send");
    assert_eq!(begun.text, "a");
    // One being sent cannot be taken back; one waiting can.
    assert!(outbox.with(|held| held.take(begun.id)).is_err());
    let b = outbox.read(|held| held.rows(&key("s1"))[1].id);
    let (taken, changed) = outbox.with(|held| held.take(b)).expect("taken");
    assert_eq!(taken.text, "b");
    assert_eq!(changed.rows.len(), 1);
}

#[test]
fn stop_all_drains_what_waits_at_once_and_leaves_the_one_being_sent() {
    let (_dir, _, outbox) = outbox();
    push(&outbox, "s1", "a");
    push(&outbox, "s1", "b");
    push(&outbox, "s1", "c");
    push(&outbox, "s2", "other");
    outbox.with(|held| held.begin(&key("s1")));

    let (taken, changed) = outbox.with(|held| held.drain(&key("s1")));

    let taken: Vec<&str> = taken.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(taken, ["b", "c"]);
    assert_eq!(changed.rows.len(), 1);
    assert_eq!(texts(&outbox, "s2"), ["other"]);
}

#[test]
fn every_message_kept_from_before_a_restart_is_checked_before_it_goes_again() {
    let (dir, kept, outbox) = outbox();
    push(&outbox, "s1", "first");
    push(&outbox, "s1", "second");
    outbox.with(|held| held.begin(&key("s1")));
    outbox.sync();
    drop(outbox);

    let again = Outbox::load(kept, dir.path().join("cache"), runtime());
    assert_eq!(texts(&again, "s1"), ["first", "second"]);
    assert_eq!(again.read(Held::waiting), [key("s1")]);
    let first = again
        .with(|held| held.begin(&key("s1")))
        .expect("a message to send");
    let second = again
        .with(|held| held.begin(&key("s1")))
        .expect("another message to send");
    // Waiting on disk does not mean nothing went: the file lags the sends.
    assert!(first.unsure);
    assert!(second.unsure);
    assert_eq!(push(&again, "s1", "third"), 2);
}

#[test]
fn images_are_cached_and_go_with_their_message() {
    let (dir, kept, outbox) = outbox();
    let with_image = Draft {
        images: vec![image("shot.png")],
        ..draft("look")
    };
    let (id, _) = outbox.with(|held| held.push(&key("s1"), with_image));
    outbox.sync();

    let messages = fs::read_to_string(kept.join(MESSAGES)).expect("the messages' file");
    assert!(messages.contains("shot.png"));
    assert!(!messages.contains("aGVsbG8="));
    let cache = dir.path().join("cache");
    let file = cache.join(IMAGES).join(image_file(id, 0));
    assert_eq!(fs::read_to_string(&file).expect("the image"), "aGVsbG8=");
    assert!(!kept.join(IMAGES).exists());

    let again = Outbox::load(kept, cache, runtime());
    let (message, _) = again.with(|held| held.take(id)).expect("taken");
    assert_eq!(&*message.images[0].data, "aGVsbG8=");
    again.sync();
    assert!(!file.exists());
}

#[test]
fn an_image_queued_before_the_cache_move_can_still_be_loaded() {
    let (dir, kept, outbox) = outbox();
    let with_image = Draft {
        images: vec![image("shot.png")],
        ..draft("look")
    };
    let (id, _) = outbox.with(|held| held.push(&key("s1"), with_image));
    outbox.sync();

    let cache = dir.path().join("cache");
    let legacy = kept.join(IMAGES);
    fs::rename(cache.join(IMAGES), &legacy).unwrap();
    let again = Outbox::load(kept, cache, runtime());
    let (message, _) = again.with(|held| held.take(id)).expect("taken");
    assert_eq!(&*message.images[0].data, "aGVsbG8=");
    again.sync();
    assert!(!legacy.join(image_file(id, 0)).exists());
}

fn entry(kind: AgentEntryKind, text: &str) -> AgentEntry {
    AgentEntry {
        kind,
        text: text.into(),
        tool: None,
        sent_at: None,
    }
}

fn user(text: &str) -> AgentEntry {
    entry(AgentEntryKind::User {}, text)
}

fn agent(text: &str) -> AgentEntry {
    entry(AgentEntryKind::Agent {}, text)
}

fn kept(text: &str, images: &[&str], seen: Option<Seen>) -> Message {
    Message {
        id: 0,
        machine_id: "build-box".into(),
        agent: "claude".into(),
        session: "s1".into(),
        how: Kind::Steer,
        text: text.into(),
        images: images.iter().map(|name| image(name).into()).collect(),
        files: Vec::new(),
        root: String::new(),
        mentions: Vec::new(),
        resume: None,
        resumed_from: None,
        state: Stage::Waiting,
        unsure: true,
        seen,
        reading: None,
        window: String::new(),
        prior_copies: None,
        settled: false,
    }
}

fn log<'a>(queued: &'a [String], earlier: u64, entries: &'a [AgentEntry]) -> Log<'a> {
    Log {
        queued,
        earlier,
        entries,
    }
}

#[test]
fn a_dropped_send_counts_as_taken_only_for_what_came_after_it() {
    let seen = |entries, queued: &[&str]| {
        Some(Seen {
            entries,
            queued: queued.iter().map(|q| q.to_string()).collect(),
        })
    };
    let entries = [user("yes"), agent("done")];

    // An older "yes" before the send is not this one.
    assert!(!holds(
        &log(&[], 0, &entries),
        &kept("yes", &[], seen(2, &[]))
    ));
    // A "yes" after it is.
    let after = [user("yes"), agent("done"), user("yes")];
    assert!(holds(&log(&[], 0, &after), &kept("yes", &[], seen(2, &[]))));
    // The same words inside a longer message are not it.
    let longer = [user("yes please")];
    assert!(!holds(
        &log(&[], 0, &longer),
        &kept("yes", &[], seen(0, &[]))
    ));
    // One more queued copy than the window saw is it; the same count is not.
    let one = ["yes".to_string()];
    assert!(holds(&log(&one, 0, &[]), &kept("yes", &[], seen(0, &[]))));
    assert!(!holds(
        &log(&one, 0, &[]),
        &kept("yes", &[], seen(0, &["yes"]))
    ));
    // Without what the window saw, only the newest user entry counts.
    assert!(holds(
        &log(&[], 0, &[agent("x"), user("yes")]),
        &kept("yes", &[], None)
    ));
    assert!(!holds(
        &log(&[], 0, &[user("yes"), user("no")]),
        &kept("yes", &[], None)
    ));
}

#[test]
fn words_that_answer_a_form_settle_their_steer() {
    let after = |entries| {
        Some(Seen {
            entries,
            queued: Vec::new(),
        })
    };
    let answered = entry(AgentEntryKind::Question {}, "Answered: Nah, lightning");
    let message = kept("Nah, lightning", &[], after(1));

    assert!(holds(
        &log(&[], 0, &[agent("Which?"), answered.clone()]),
        &message
    ));
    assert!(holds(
        &log(&[], 0, std::slice::from_ref(&answered)),
        &kept("nah, lightning", &[], None)
    ));
    // An answer before the send, or with other words, is not it.
    assert!(!holds(
        &log(&[], 0, &[answered.clone(), agent("ok")]),
        &message
    ));
    let other = entry(AgentEntryKind::Question {}, "Answered: Card");
    assert!(!holds(&log(&[], 0, &[agent("Which?"), other]), &message));
    // A steer with a picture is never a form's answer.
    assert!(!holds(
        &log(&[], 0, &[agent("Which?"), answered]),
        &kept("Nah, lightning", &["a.png"], after(1))
    ));
}

#[test]
fn an_image_only_message_is_found_by_its_image_lines() {
    let message = kept("", &["shot.png"], Some(Seen::default()));
    let queued = ["[Image: shot.png]".to_string()];

    assert!(holds(&log(&queued, 0, &[]), &message));
    assert!(holds(&log(&[], 5, &[user("[image: image-abc]")]), &message));
    assert!(!holds(&log(&[], 5, &[user("hello")]), &message));
}

#[test]
fn a_message_the_node_cut_is_still_found() {
    let long = "x".repeat(20 * 1024);
    let cut = user(&long[..16 * 1024]);
    let message = kept(&long, &[], None);

    assert!(holds(&log(&[], 0, &[cut]), &message));
    assert!(!holds(
        &log(&[], 0, &[user(&"y".repeat(16 * 1024))]),
        &message
    ));
}

#[tokio::test]
async fn coalesced_orders_precede_later_messages_across_a_degraded_link() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    let now = Instant::now();
    let (r1, a1) = oneshot::channel();
    let (r2, a2) = oneshot::channel();

    outbox.with(|held| {
        held.push_order(
            &s1,
            OrderKind::Configure {
                model: Some(ModelId::from("opus")),
                effort: None,
                fast: None,
            },
            now,
            Some(r1),
        );
        held.push_order(
            &s1,
            OrderKind::Configure {
                model: None,
                effort: Some(Effort::High),
                fast: Some(true),
            },
            now,
            Some(r2),
        );
        held.push(&s1, draft("run tests"));
    });

    // Two Configure orders before the prompt coalesce, superseding the first waiter immediately.
    assert_eq!(a1.await, Ok(OrderAnswer::Queued));

    let mut link = Fake {
        orders: VecDeque::from([Err(DesktopError::Lost("build-box".into()))]),
        ..Fake::default()
    };
    flush(&outbox, &s1, &mut link).await;

    assert_eq!(a2.await, Ok(OrderAnswer::Queued));
    assert_eq!(link.waits, 1);
    assert_eq!(
        link.ordered,
        [OrderKind::Configure {
            model: Some(ModelId::from("opus")),
            effort: Some(Effort::High),
            fast: Some(true),
        }]
    );
    assert_eq!(link.sent, ["run tests"]);
    assert_eq!(link.events.len(), 2);
    assert!(link.events[0].starts_with("ord:Configure"));
    assert_eq!(link.events[1], "msg:run tests");
}

#[tokio::test]
async fn close_preserves_drafts_when_refused_and_drains_once_accepted() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    let now = Instant::now();

    push(&outbox, "s1", "pending prompt");
    outbox.with(|held| {
        held.push_order(&s1, OrderKind::Cancel, now, None);
        let (_, changed, _) = held.push_order(&s1, OrderKind::Close, now, None);
        assert!(
            changed.is_none(),
            "drafts stay persisted until close succeeds"
        );
    });
    assert_eq!(texts(&outbox, "s1"), ["pending prompt"]);

    // `Close` runs ahead of the queued prompt, and if the node refuses `Close`, the prompt stays waiting.
    let step = outbox.with(|held| held.begin_step(&s1, now));
    let Some(Step::Order(close_order)) = step else {
        panic!("expected Close order first, got {step:?}");
    };
    assert_eq!(close_order.kind, OrderKind::Close);
    outbox.with(|held| {
        held.order_refused(close_order.id, "cannot close".into());
    });
    assert_eq!(texts(&outbox, "s1"), ["pending prompt"]);

    // Once Close succeeds, the queued prompt is drained without being sent.
    outbox.with(|held| {
        held.push_order(&s1, OrderKind::Close, now, None);
    });
    let mut ok_link = Fake {
        orders: VecDeque::from([
            Ok(()),
            Err(DesktopError::Api(ApiError::Conflict {
                message: "already answered".into(),
            })),
        ]),
        ..Fake::default()
    };
    let (reply, answer) = oneshot::channel();
    let s2 = key("s2");
    outbox.with(|held| {
        held.push_order(
            &s2,
            OrderKind::Answer {
                question: 7,
                reply: "allow".into(),
            },
            now,
            Some(reply),
        );
    });

    flush(&outbox, &s1, &mut ok_link).await;
    flush(&outbox, &s2, &mut ok_link).await;

    assert!(texts(&outbox, "s1").is_empty());
    assert!(ok_link.sent.is_empty(), "drained prompt must not be sent");
    assert_eq!(ok_link.ordered, [OrderKind::Close]);
    assert_eq!(answer.await, Ok(OrderAnswer::Sent));
}

#[tokio::test]
async fn configure_stays_ordered_around_queued_prompts_and_stops_do_not_replay() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    let now = Instant::now();

    outbox.with(|held| {
        held.push_order(
            &s1,
            OrderKind::Configure {
                model: Some("model-a".into()),
                effort: None,
                fast: None,
            },
            now,
            None,
        );
    });
    push(&outbox, "s1", "prompt for model a");
    outbox.with(|held| {
        held.push_order(
            &s1,
            OrderKind::Configure {
                model: Some("model-b".into()),
                effort: None,
                fast: None,
            },
            now,
            None,
        );
        held.push_order(
            &s1,
            OrderKind::Configure {
                model: Some("model-c".into()),
                effort: None,
                fast: None,
            },
            now,
            None,
        );
    });

    let mut link = Fake {
        orders: VecDeque::from([Ok(()), Ok(())]),
        sends: VecDeque::from([Ok(Vec::new())]),
        ..Fake::default()
    };
    flush(&outbox, &s1, &mut link).await;

    assert_eq!(
        link.events,
        [
            "ord:Configure { model: Some(ModelId(\"model-a\")), effort: None, fast: None }",
            "msg:prompt for model a",
            "ord:Configure { model: Some(ModelId(\"model-c\")), effort: None, fast: None }",
        ]
    );

    // A dropped ack on Cancel is treated as completed rather than replayed on a later turn.
    let s2 = key("s2");
    outbox.with(|held| {
        held.push_order(&s2, OrderKind::Cancel, now, None);
    });
    let mut unsure_link = Fake {
        orders: VecDeque::from([Err(DesktopError::Unsure("node".into()))]),
        ..Fake::default()
    };
    flush(&outbox, &s2, &mut unsure_link).await;
    assert_eq!(unsure_link.waits, 0, "Cancel must not wait to retry");
    assert!(outbox.with(|held| held.begin_step(&s2, now).is_none()));
}

#[tokio::test]
async fn files_upload_before_their_message_goes_and_a_second_message_waits_behind() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), with_files("Read these", &["a.txt"])));
    push(&outbox, "s1", "Then this");
    // Its row says what is being done, from the first change.
    assert_eq!(
        outbox.read(|held| held.rows(&key("s1")))[0].state,
        "waiting"
    );
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(
        link.events,
        [
            "up:a.txt",
            "msg:Read these\n\n@src/lib.rs @/cache/a.txt",
            "msg:Then this"
        ]
    );
    let first = &link.changes[0].rows[0];
    assert_eq!(
        (first.state, first.text.as_str()),
        ("uploading", "Read these")
    );
    assert!(unsent(&outbox, "s1").is_empty());
}

#[tokio::test]
async fn every_change_takes_a_newer_revision_and_a_list_says_which_it_is_as_of() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), with_files("Read these", &["a.txt"])));
    push(&outbox, "s1", "Then this");
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    let revisions: Vec<u64> = link.changes.iter().map(|c| c.revision).collect();
    assert!(revisions.len() > 2, "{revisions:?}");
    assert!(
        revisions.windows(2).all(|pair| pair[0] < pair[1]),
        "{revisions:?}"
    );
    // A read taken now is as new as the last change, so an older reply is never drawn over it.
    let listed = outbox.read(|held| held.listed(&key("s1")));
    assert_eq!(Some(listed.revision), revisions.last().copied());
}

fn held_up(release: Option<oneshot::Receiver<()>>) -> (Fake, oneshot::Receiver<()>) {
    let (started, began) = oneshot::channel();
    let slow = Fake {
        started: Some(started),
        release,
        ..Fake::default()
    };
    (slow, began)
}

#[tokio::test]
async fn a_stop_goes_out_while_a_file_uploads_and_the_message_keeps_its_place() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    outbox.with(|held| held.push(&s1, with_files("Read these", &["a.txt"])));
    push(&outbox, "s1", "Then this");
    let (release, held_until) = oneshot::channel();
    let (mut slow, began) = held_up(Some(held_until));
    let mut free = Fake::default();

    let flusher = flush(&outbox, &s1, &mut slow);
    let stop = async {
        began.await.expect("the upload began");
        let (_, _, flusher) =
            outbox.with(|held| held.push_order(&s1, OrderKind::Cancel, Instant::now(), None));
        assert!(!flusher, "the session's flusher is busy uploading");
        assert!(outbox.with(|held| held.start_urgent(&s1)));
        flush_urgent(&outbox, &s1, &mut free).await;

        assert_eq!(free.ordered, [OrderKind::Cancel]);
        assert!(free.sent.is_empty());
        release.send(()).expect("the upload waits");
    };
    tokio::join!(flusher, stop);

    // The message went after its upload, then the one behind it.
    assert_eq!(
        slow.events,
        [
            "up:a.txt",
            "msg:Read these\n\n@src/lib.rs @/cache/a.txt",
            "msg:Then this"
        ]
    );
    assert!(slow.ordered.is_empty());
}

#[tokio::test]
async fn an_order_kept_behind_a_message_is_given_an_urgent_lane_when_that_message_uploads() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    outbox.with(|held| {
        held.push(&s1, with_files("Read these", &["a.txt"]));
        held.push_order(&s1, OrderKind::StopAll, Instant::now(), None);
    });
    let (mut slow, _) = held_up(None);

    flush(&outbox, &s1, &mut slow).await;

    assert_eq!(slow.lanes, [s1]);
    assert_eq!(slow.ordered, [OrderKind::StopAll]);
}

#[tokio::test]
async fn a_close_pressed_while_the_session_resumes_waits_and_closes_the_one_that_resumed() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    outbox.with(|held| held.push(&s1, resuming("first")));
    let (release, held_until) = oneshot::channel();
    let (mut slow, _) = held_up(None);
    let (began, resume_began) = oneshot::channel();
    slow.resume_started = Some(began);
    slow.resume_release = Some(held_until);

    let flusher = flush(&outbox, &s1, &mut slow);
    let close = async {
        resume_began.await.expect("the resume began");
        outbox.with(|held| held.push_order(&s1, OrderKind::Close, Instant::now(), None));
        // The session has no final id yet: no lane may send it to the ended one.
        assert!(!outbox.with(|held| held.start_urgent(&s1)));
        assert!(
            outbox
                .with(|held| held.begin_urgent(&s1, Instant::now()))
                .is_none()
        );
        release.send(()).expect("the resume waits");
    };
    tokio::join!(flusher, close);

    assert_eq!(slow.ordered, [OrderKind::Close]);
    assert_eq!(slow.ordered_on, ["s2"]);
    assert_eq!(slow.went_to, ["s2"]);
}

/// A message to an ended session with a pick, whose session gets `order` while it resumes. The
/// order waits for the new session, goes out on the urgent lane while the pick is applied, and
/// the message must then never be sent.
async fn an_order_while_the_session_resumes_and_a_pick_applies(order: OrderKind) {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    let pick = Pick {
        model: None,
        effort: Some(Effort::High),
        fast: None,
    };
    let message = Draft {
        resume: Some(Resume {
            pick: Some(pick),
            ..Resume::default()
        }),
        ..draft("first")
    };
    outbox.with(|held| held.push(&s1, message));
    let (release_resume, resume_held) = oneshot::channel();
    let (release_pick, pick_held) = oneshot::channel();
    let (mut slow, _) = held_up(None);
    let (resume_began, resume_started) = oneshot::channel();
    let (pick_began, pick_started) = oneshot::channel();
    slow.resume_started = Some(resume_began);
    slow.resume_release = Some(resume_held);
    slow.configure_started = Some(pick_began);
    slow.configure_release = Some(pick_held);
    let mut free = Fake::default();

    let flusher = flush(&outbox, &s1, &mut slow);
    let pressed = async {
        resume_started.await.expect("the resume began");
        outbox.with(|held| held.push_order(&s1, order.clone(), Instant::now(), None));
        release_resume.send(()).expect("the resume waits");
        pick_started.await.expect("the pick is being applied");
        // The lane runs now, on the new session, while the message still waits on its pick.
        flush_urgent(&outbox, &key("s2"), &mut free).await;
        release_pick.send(()).expect("the pick waits");
    };
    tokio::join!(flusher, pressed);

    assert_eq!(free.ordered, [order]);
    assert_eq!(free.ordered_on, ["s2"]);
    assert!(slow.sent.is_empty(), "the message must not be sent");
    assert!(texts(&outbox, "s2").is_empty(), "no failed row is left");
}

#[tokio::test]
async fn a_close_while_the_session_resumes_takes_the_message_with_it_whatever_it_still_has_to_do() {
    an_order_while_the_session_resumes_and_a_pick_applies(OrderKind::Close).await;
}

#[tokio::test]
async fn a_stop_while_the_session_resumes_takes_back_what_was_sent_to_it() {
    an_order_while_the_session_resumes_and_a_pick_applies(OrderKind::Cancel).await;
}

#[tokio::test]
async fn a_close_during_an_upload_takes_the_uploading_message_with_the_session() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    outbox.with(|held| held.push(&s1, with_files("Read these", &["a.txt"])));
    push(&outbox, "s1", "Then this");
    let (release, held_until) = oneshot::channel();
    let (mut slow, began) = held_up(Some(held_until));
    let mut free = Fake::default();

    let flusher = flush(&outbox, &s1, &mut slow);
    let close = async {
        began.await.expect("the upload began");
        outbox.with(|held| held.push_order(&s1, OrderKind::Close, Instant::now(), None));
        assert!(outbox.with(|held| held.start_urgent(&s1)));
        flush_urgent(&outbox, &s1, &mut free).await;
        release.send(()).expect("the upload waits");
    };
    tokio::join!(flusher, close);

    assert_eq!(free.ordered, [OrderKind::Close]);
    // Nothing goes to the closed session, and no failed message is left on it.
    assert!(slow.sent.is_empty());
    assert!(texts(&outbox, "s1").is_empty());
}

#[test]
fn an_order_expires_in_the_urgent_lane_too_and_its_time_starts_when_its_session_resumed() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    let start = Instant::now();
    outbox.with(|held| held.push(&s1, with_files("Read these", &["a.txt"])));
    outbox.with(|held| held.begin_step(&s1, start));
    outbox.with(|held| held.push_order(&s1, OrderKind::Cancel, start, None));

    // Held for longer than its time, it is not sent late.
    assert!(
        outbox
            .with(|held| held.begin_urgent(&s1, start + ORDER_TTL * 2))
            .is_none()
    );

    // One that waited for a resume has its whole time once it could go.
    let s2 = key("s2");
    outbox.with(|held| held.push(&s2, resuming("first")));
    outbox.with(|held| held.begin_step(&s2, start));
    outbox.with(|held| held.push_order(&s2, OrderKind::Cancel, start, None));
    outbox.with(|held| held.resumed(2, "s3".into()));
    assert!(
        outbox
            .with(|held| held.begin_urgent(&key("s3"), start + ORDER_TTL))
            .is_some()
    );
}

#[test]
fn the_redirect_to_a_resumed_session_survives_a_restart_while_its_messages_are_kept() {
    let (dir, kept, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), resuming("first")));
    outbox.with(|held| held.begin_step(&key("s1"), Instant::now()));
    outbox.with(|held| held.resumed(0, "s2".into()));
    outbox.sync();

    let again = Outbox::load(kept, dir.path().join("cache"), runtime());

    assert_eq!(again.read(|held| held.resolve(&key("s1"))), key("s2"));
    assert_eq!(again.read(|held| held.listed(&key("s1"))).rows.len(), 1);
}

#[test]
fn only_stops_closes_and_answers_skip_a_resume_or_an_upload() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");
    let configure = OrderKind::Mode {
        mode: "plan".into(),
    };
    outbox.with(|held| held.push(&s1, with_files("first", &["a.txt"])));
    outbox.with(|held| held.begin_step(&s1, Instant::now()));
    outbox.with(|held| held.push_order(&s1, configure, Instant::now(), None));
    assert!(!outbox.with(|held| held.start_urgent(&s1)));

    outbox.with(|held| held.push_order(&s1, OrderKind::Cancel, Instant::now(), None));
    assert!(outbox.with(|held| held.start_urgent(&s1)));
    let order = outbox
        .with(|held| held.begin_urgent(&s1, Instant::now()))
        .expect("the cancel");
    assert_eq!(order.kind, OrderKind::Cancel);
    assert!(
        outbox
            .with(|held| held.begin_urgent(&s1, Instant::now()))
            .is_none()
    );
}

#[tokio::test]
async fn a_refused_upload_leaves_a_failed_row_with_its_files_and_sends_nothing_of_it() {
    let (_dir, _, outbox) = outbox();
    let id = outbox
        .with(|held| held.push(&key("s1"), with_files("Read these", &["a.txt"])))
        .0;
    push(&outbox, "s1", "Then this");
    let mut link = Fake {
        uploads: VecDeque::from([Err(DesktopError::BadRequest("no space left".into()))]),
        ..Fake::default()
    };

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(link.events, ["msg:Then this"]);
    let rows = outbox.read(|held| held.rows(&key("s1")));
    assert_eq!(
        (rows[0].state, rows[0].reason.as_deref()),
        ("failed", Some("no space left"))
    );
    // Edit gives the text and the files back, unchanged.
    let (message, _) = outbox.with(|held| held.take(id)).expect("taken");
    let taken = message.taken();
    assert_eq!(taken.text, "Read these");
    assert_eq!(taken.files[0].name, "a.txt");
    assert_eq!(taken.mentions, ["src/lib.rs"]);
}

#[tokio::test]
async fn a_dropped_link_during_an_upload_waits_and_the_message_goes_once() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), with_files("Read these", &["a.txt"])));
    let mut link = Fake {
        uploads: VecDeque::from([Err(DesktopError::Offline("build-box".into()))]),
        ..Fake::default()
    };

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(link.waits, 1);
    assert_eq!(
        link.events,
        ["up:a.txt", "msg:Read these\n\n@src/lib.rs @/cache/a.txt"]
    );
    assert!(link.checked.is_empty());
}

#[test]
fn files_not_uploaded_yet_survive_a_restart_and_are_not_read_as_sent() {
    let (dir, kept, outbox) = outbox();
    let id = outbox
        .with(|held| held.push(&key("s1"), with_files("Read these", &["a.txt"])))
        .0;
    outbox.with(|held| held.begin(&key("s1")));
    outbox.sync();

    let again = Outbox::load(kept, dir.path().join("cache"), runtime());
    let (message, _) = again.with(|held| held.take(id)).expect("taken");

    assert_eq!(&*message.files[0].data, "aGVsbG8=");
    assert!(!message.unsure);
    assert_eq!(message.state, Stage::Waiting);
}

#[test]
fn a_file_lost_from_the_cache_fails_its_message_instead_of_sending_it_without() {
    let (dir, kept, outbox) = outbox();
    let id = outbox
        .with(|held| held.push(&key("s1"), with_files("Read these", &["a.txt"])))
        .0;
    outbox.sync();
    fs::remove_file(
        dir.path()
            .join("cache")
            .join(IMAGES)
            .join(image_file(files_id(id), 0)),
    )
    .unwrap();

    let again = Outbox::load(kept, dir.path().join("cache"), runtime());
    let rows = again.read(|held| held.rows(&key("s1")));

    assert_eq!(rows[0].state, "failed");
    assert!(again.read(|held| held.waiting()).is_empty());
}

#[test]
fn mentions_follow_the_typed_words_and_pictures_alone_get_a_request() {
    let paths = vec!["a b.png".to_string(), "c.png".to_string()];
    assert_eq!(
        with_mentions("Look", &paths, 0, false),
        "Look\n\n@\"a b.png\" @c.png"
    );
    assert_eq!(
        with_mentions(" ", &paths[1..], 0, true),
        "Check this image.\n\n@c.png"
    );
    assert_eq!(
        with_mentions("", &paths, 0, true).lines().next(),
        Some("Check these images.")
    );
    assert_eq!(with_mentions("", &[], 0, false), "");
}

#[tokio::test]
async fn an_ended_session_resumes_once_then_the_messages_go_on_in_the_new_one_in_order() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), resuming("first")));
    // The window still shows the session as ended: this one asks to resume too.
    outbox.with(|held| held.push(&key("s1"), resuming("second")));
    let rows = outbox.read(|held| held.rows(&key("s1")));
    assert_eq!(rows.len(), 2);
    assert!(outbox.read(|held| held.messages[1].resume.is_none()));
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(link.events, ["resume", "msg:first", "msg:second"]);
    assert_eq!(link.resumed, 1);
    assert_eq!(link.went_to, ["s2", "s2"]);
    // Its first row said what was being done, and the window was sent to the new session.
    assert_eq!(link.changes[0].rows[0].state, "resuming");
    assert!(unsent(&outbox, "s2").is_empty());
}

#[tokio::test]
async fn a_send_to_the_old_session_after_it_resumed_is_sent_on_and_never_resumes_again() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), resuming("first")));
    let mut link = Fake::default();
    flush(&outbox, &key("s1"), &mut link).await;

    // A window that has not opened the new session yet sends once more to the old one.
    let (_, flusher) = outbox.with(|held| held.push(&key("s1"), resuming("late")));
    assert!(flusher);
    assert_eq!(outbox.read(|held| held.resolve(&key("s1"))), key("s2"));
    assert!(outbox.read(|held| held.messages[0].resume.is_none()));
    flush(&outbox, &key("s2"), &mut link).await;

    assert_eq!(link.resumed, 1);
    assert_eq!(link.went_to, ["s2", "s2"]);
}

#[test]
fn a_read_or_a_take_back_for_the_ended_session_reaches_the_one_that_resumed() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), resuming("first")));
    outbox.with(|held| held.begin_step(&key("s1"), Instant::now()));
    outbox.with(|held| held.resumed(0, "s2".into()));

    // The window still on the ended id lists what waits on the new one.
    let listed = outbox.read(|held| held.listed(&key("s1")));
    assert_eq!(listed.rows.len(), 1);
    assert_eq!(listed.session, "s2");
    // The one being sent is left to go; once it waits again it comes back.
    let drain = || {
        outbox
            .with(|held| held.drain(&held.resolve(&key("s1"))))
            .0
            .len()
    };
    assert_eq!(drain(), 0);
    outbox.with(|held| held.wait(0, false));
    assert_eq!(drain(), 1);
}

#[tokio::test]
async fn a_refused_resume_leaves_a_failed_row_and_sends_nothing() {
    let (_dir, _, outbox) = outbox();
    let id = outbox
        .with(|held| held.push(&key("s1"), resuming("first")))
        .0;
    let mut link = Fake {
        resumes: VecDeque::from([Err(DesktopError::BadRequest("Could not resume".into()))]),
        ..Fake::default()
    };

    flush(&outbox, &key("s1"), &mut link).await;

    assert!(link.sent.is_empty());
    let rows = outbox.read(|held| held.rows(&key("s1")));
    assert_eq!(
        (rows[0].state, rows[0].reason.as_deref()),
        ("failed", Some("Could not resume"))
    );
    // Edit gives the words back; sending again asks to resume again.
    outbox.with(|held| held.take(id)).expect("taken");
    outbox.with(|held| held.push(&key("s1"), resuming("again")));
    assert!(outbox.read(|held| held.messages[0].resume.is_some()));
}

#[tokio::test]
async fn a_dropped_link_before_the_resume_waits_and_the_session_resumes_once() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), resuming("first")));
    let mut link = Fake {
        resumes: VecDeque::from([Err(DesktopError::Offline("build-box".into()))]),
        ..Fake::default()
    };

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(link.waits, 1);
    assert_eq!(link.resumed, 1);
    assert_eq!(link.events, ["resume", "msg:first"]);
}

#[tokio::test]
async fn the_picks_apply_to_the_resumed_session_before_the_message_and_its_files_after() {
    let (_dir, _, outbox) = outbox();
    let pick = Pick {
        model: None,
        effort: Some(Effort::High),
        fast: None,
    };
    let mut draft = with_files("Read", &["a.txt"]);
    draft.resume = Some(Resume {
        pick: Some(pick),
        ..Resume::default()
    });
    outbox.with(|held| held.push(&key("s1"), draft));
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(
        link.events,
        [
            "resume",
            "configure:s2",
            "up:a.txt",
            "msg:Read\n\n@src/lib.rs @/cache/a.txt"
        ]
    );
    // The window that sent it hears the pick that was applied, not the one it holds by then.
    let resumed: Vec<&Changed> = link.changes.iter().filter(|c| c.pick.is_some()).collect();
    assert_eq!(resumed.len(), 1);
    assert_eq!(
        resumed[0].pick.as_ref().and_then(|p| p.effort),
        Some(Effort::High)
    );
}

#[test]
fn a_resume_cut_short_by_a_restart_fails_its_message_and_those_behind_instead_of_resuming_again() {
    let (dir, kept, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), resuming("first")));
    push(&outbox, "s1", "behind");
    push(&outbox, "s9", "elsewhere");
    outbox.with(|held| held.begin(&key("s1")));
    outbox.sync();

    let again = Outbox::load(kept, dir.path().join("cache"), runtime());
    let rows = again.read(|held| held.rows(&key("s1")));

    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.state == "failed"));
    assert!(
        rows[0]
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("may have resumed"))
    );
    // Nothing of that session goes; another session's message still does.
    assert_eq!(again.read(|held| held.waiting()), [key("s9")]);
}

#[tokio::test]
async fn a_message_behind_a_refused_resume_resumes_in_its_place_once() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), resuming("first")));
    outbox.with(|held| held.push(&key("s1"), resuming("second")));
    let mut link = Fake {
        resumes: VecDeque::from([Err(DesktopError::BadRequest("Could not resume".into()))]),
        ..Fake::default()
    };

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(link.events, ["resume", "msg:second"]);
    assert_eq!(link.resumed, 1);
    assert_eq!(link.went_to, ["s2"]);
    // The refused one goes on with the session, failed, for the user to Edit.
    let rows = unsent(&outbox, "s2");
    assert_eq!((rows.len(), rows[0].state), (1, "failed"));
}

#[tokio::test]
async fn a_message_behind_one_taken_back_before_it_resumed_carries_the_resume() {
    let (_dir, _, outbox) = outbox();
    let first = outbox
        .with(|held| held.push(&key("s1"), resuming("first")))
        .0;
    outbox.with(|held| held.push(&key("s1"), resuming("second")));
    outbox.with(|held| held.take(first)).expect("taken");
    assert!(outbox.read(|held| held.messages[0].resume.is_some()));
    let mut link = Fake::default();

    flush(&outbox, &key("s1"), &mut link).await;

    assert_eq!(link.events, ["resume", "msg:second"]);
    assert_eq!(link.went_to, ["s2"]);
}

#[tokio::test]
async fn a_resume_whose_answer_never_came_fails_every_message_waiting_for_that_session() {
    let (_dir, _, outbox) = outbox();
    outbox.with(|held| held.push(&key("s1"), resuming("first")));
    outbox.with(|held| held.push(&key("s1"), resuming("second")));
    let mut link = Fake {
        resumes: VecDeque::from([Err(DesktopError::TimedOut("build-box".into()))]),
        ..Fake::default()
    };

    flush(&outbox, &key("s1"), &mut link).await;

    // It may have resumed: nothing is resumed again, nothing goes to the ended session.
    assert_eq!(link.resumed, 0);
    assert!(link.sent.is_empty());
    let rows = outbox.read(|held| held.rows(&key("s1")));
    assert!(rows.iter().all(|row| row.state == "failed"));
    assert_eq!(rows.len(), 2);
}

#[test]
fn a_file_over_the_limit_is_named_and_a_file_within_it_is_not() {
    let small: KeptImage = image("a.txt").into();
    let big: KeptImage = PastedImage {
        data: "QUJD".repeat(4),
        ..image("big.bin")
    }
    .into();
    // "aGVsbG8=" is 5 bytes, the other 12.
    assert_eq!(base64_size(&small.data), 5);
    assert_eq!(base64_size(&big.data), 12);
    assert_eq!(too_big(std::slice::from_ref(&small), 5), None);
    let reason = too_big(&[small, big], 11).expect("refused");
    assert!(reason.starts_with("big.bin is larger than"));
}

#[tokio::test]
async fn a_resumed_message_settles_when_compaction_replays_fewer_entries_than_before() {
    for target in ["s1", "s2"] {
        let (_dir, _, outbox) = outbox();
        let s1 = key("s1");
        outbox.with(|held| {
            held.settled(&s1, &log(&[], 500, &[agent("before compaction")]));
            held.push(
                &s1,
                Draft {
                    images: vec![image("shot.png")],
                    seen: Some(Seen {
                        entries: 500,
                        queued: Vec::new(),
                    }),
                    ..resuming("fix click crash")
                },
            );
        });

        let mut link = Fake {
            resumed_session: Some(target),
            ..Fake::default()
        };
        flush(&outbox, &s1, &mut link).await;

        let active = key(target);
        assert_eq!(outbox.read(|held| held.rows(&active))[0].state, "sent");

        // Replayed after compaction at index 405 (< 500), followed by tool output.
        let replayed = [
            user("fix click crash\n[image: image-0123456789abcdef]"),
            agent("fixed"),
        ];
        let changed = outbox
            .with(|held| held.settled(&active, &log(&[], 405, &replayed)))
            .expect("the sent row settles despite the lower post-compaction index");
        assert!(changed.rows.is_empty());
        assert!(outbox.read(|held| held.rows(&active)).is_empty());
    }
}

#[tokio::test]
async fn repeated_bare_resumes_replace_failed_rows_and_coalesce_while_in_flight() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");

    // Pressing continue repeatedly while waiting coalesces into a single bare resume.
    let (first_id, _) = outbox.with(|held| held.push(&s1, resuming("")));
    let (second_id, _) = outbox.with(|held| held.push(&s1, resuming("")));
    assert_eq!(first_id, second_id);
    assert_eq!(outbox.read(|held| held.rows(&s1)).len(), 1);

    // Repeated refused bare resumes replace the previous failed bare row instead of stacking.
    for _ in 0..4 {
        outbox.with(|held| held.push(&s1, resuming("")));
        let mut link = Fake {
            resumes: VecDeque::from([Err(DesktopError::BadRequest("Could not resume".into()))]),
            ..Fake::default()
        };
        flush(&outbox, &s1, &mut link).await;
    }

    let rows = outbox.read(|held| held.rows(&s1));
    assert_eq!(rows.len(), 1, "only the latest failed bare resume stays");
    assert_eq!(rows[0].state, "failed");

    // Sending a message with words drops the empty failed bare row and resumes cleanly.
    outbox.with(|held| held.push(&s1, resuming("continue work")));
    assert_eq!(outbox.read(|held| held.rows(&s1)).len(), 1);
    let mut link = Fake::default();
    flush(&outbox, &s1, &mut link).await;
    assert_eq!(link.events, ["resume", "msg:continue work"]);
}

#[tokio::test]
async fn a_sent_steer_settles_even_when_transcript_indices_shift_downward() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");

    // Prior follow pushes saw 32 entries (0..32) without the new message.
    outbox.with(|held| {
        held.settled_with(
            &s1,
            0,
            &log(&[], 23, &[user("initial prompt"), agent("working")]),
            false,
        );
        // Simulate a tail patch that only sends entry 31, keeping earlier user entries in `heard`.
        held.settled_with(&s1, 23, &log(&[], 31, &[agent("still working")]), false);
        held.push(
            &s1,
            Draft {
                seen: Some(Seen {
                    entries: 32,
                    queued: Vec::new(),
                }),
                ..draft("focus only on alpha and beta")
            },
        );
    });

    let mut link = Fake::default();
    flush(&outbox, &s1, &mut link).await;
    assert_eq!(outbox.read(|held| held.rows(&s1))[0].state, "sent");

    // The node's transcript numbering shifts downward (e.g. history alignment), so the new user
    // message lands at index 30 (< seen.entries = 32) inside a coalesced frame whose end is 33.
    let shifted = [
        user("focus only on alpha and beta"),
        agent("narrowed"),
        agent("done"),
    ];
    let changed = outbox
        .with(|held| held.settled_with(&s1, 23, &log(&[], 30, &shifted), false))
        .expect("the sent row settles despite landing below seen.entries");
    assert!(changed.rows.is_empty());
    assert!(outbox.read(|held| held.rows(&s1)).is_empty());
}

#[tokio::test]
async fn a_duplicate_steer_does_not_settle_from_a_lagging_reader_and_settles_on_the_new_copy() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");

    outbox.with(|held| {
        held.settled_with(&s1, 0, &log(&[], 0, &[user("same"), agent("ok")]), false);
        held.push(
            &s1,
            Draft {
                seen: Some(Seen {
                    entries: 2,
                    queued: Vec::new(),
                }),
                ..draft("same")
            },
        );
    });

    let mut link = Fake::default();
    flush(&outbox, &s1, &mut link).await;

    // A lagging second window's push only carries the old entry at index 0.
    assert!(
        outbox
            .with(|held| held.settled_with(&s1, 0, &log(&[], 0, &[user("same")]), false))
            .is_none()
    );
    assert_eq!(texts(&outbox, "s1"), ["same"]);

    // Once the second copy arrives (even shifted down to index 1 < seen.entries = 2), it settles.
    let changed = outbox
        .with(|held| held.settled_with(&s1, 0, &log(&[], 0, &[user("same"), user("same")]), true))
        .expect("the second copy settles");
    assert!(changed.rows.is_empty());
    assert!(texts(&outbox, "s1").is_empty());
}

#[test]
fn a_push_that_beats_the_send_ack_leaves_no_stuck_sent_row() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");

    let id = outbox.with(|held| {
        held.settled_with(&s1, 0, &log(&[], 0, &[user("earlier")]), false);
        let (id, _) = held.push(
            &s1,
            Draft {
                seen: Some(Seen {
                    entries: 1,
                    queued: Vec::new(),
                }),
                ..draft("fast steer")
            },
        );
        held.begin(&s1);
        id
    });

    // Follow receives the pushed user entry while `link.send` is still awaiting its RPC reply.
    outbox.with(|held| {
        held.settled_with(
            &s1,
            0,
            &log(&[], 0, &[user("earlier"), user("fast steer")]),
            false,
        );
    });

    // Now the RPC reply arrives and calls `held.sent`: no `sent` row is left behind.
    let changed = outbox
        .with(|held| held.sent(id, Vec::new()))
        .expect("the sent change emits");
    assert!(changed.rows.is_empty());
    assert_eq!(changed.sent.len(), 1);
    assert!(outbox.read(|held| held.rows(&s1)).is_empty());
}

#[tokio::test]
async fn merged_steers_both_settle_when_the_node_combines_them_into_one_prompt() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");

    outbox.with(|held| {
        held.settled_with(&s1, 0, &log(&[], 0, &[user("start")]), false);
        held.push(
            &s1,
            Draft {
                seen: Some(Seen {
                    entries: 1,
                    queued: Vec::new(),
                }),
                ..draft("first steer")
            },
        );
        held.push(
            &s1,
            Draft {
                seen: Some(Seen {
                    entries: 1,
                    queued: Vec::new(),
                }),
                ..draft("second steer")
            },
        );
    });

    let mut link = Fake::default();
    flush(&outbox, &s1, &mut link).await;
    assert_eq!(texts(&outbox, "s1"), ["first steer", "second steer"]);

    // The node's `take_steers` merges queued steers with `\n\n`.
    let changed = outbox
        .with(|held| {
            held.settled_with(
                &s1,
                0,
                &log(
                    &[],
                    0,
                    &[user("start"), user("first steer\n\nsecond steer")],
                ),
                false,
            )
        })
        .expect("both merged steers settle");
    assert!(changed.rows.is_empty());
    assert!(texts(&outbox, "s1").is_empty());

    // Partial word matches inside merged text still do not match.
    assert!(!holds(
        &log(&[], 0, &[user("looks\n\nother")]),
        &kept("look", &[], Some(Seen::default()))
    ));
}

#[tokio::test]
async fn taking_back_one_of_two_identical_steers_still_lets_the_other_settle() {
    let (_dir, _, outbox) = outbox();
    let s1 = key("s1");

    let (first_id, _) = outbox.with(|held| {
        held.settled_with(&s1, 0, &log(&[], 0, &[user("start")]), false);
        let first = held.push(
            &s1,
            Draft {
                seen: Some(Seen {
                    entries: 5,
                    queued: Vec::new(),
                }),
                ..draft("repeat")
            },
        );
        held.push(
            &s1,
            Draft {
                seen: Some(Seen {
                    entries: 5,
                    queued: Vec::new(),
                }),
                ..draft("repeat")
            },
        );
        first
    });

    outbox.with(|held| held.take(first_id)).unwrap();
    let mut link = Fake::default();
    flush(&outbox, &s1, &mut link).await;

    // Even at a shifted index (< 5), the remaining copy settles once it appears once.
    let changed = outbox
        .with(|held| {
            held.settled_with(
                &s1,
                0,
                &log(&[], 0, &[user("start"), user("repeat")]),
                false,
            )
        })
        .expect("the remaining steer settles");
    assert!(changed.rows.is_empty());
}
