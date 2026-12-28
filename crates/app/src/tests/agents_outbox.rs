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
    /// How many times the session was resumed, and the sessions messages went to.
    resumed: usize,
    went_to: Vec<SessionId>,
    orders: VecDeque<Result<()>>,
    checks: VecDeque<Result<bool>>,
    sent: Vec<String>,
    ordered: Vec<OrderKind>,
    events: Vec<String>,
    checked: Vec<String>,
    waits: usize,
    changes: Vec<Changed>,
}

impl Link for Fake {
    async fn resume(&mut self, _: &Message) -> Result<Resumed> {
        self.resumed += 1;
        self.events.push("resume".into());
        Ok(Resumed {
            session: "s2".into(),
            row: None,
        })
    }

    async fn configure(&mut self, _: &Message, _: &Pick) -> Result<()> {
        Ok(())
    }

    async fn upload(&mut self, message: &Message) -> Result<Vec<String>> {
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

    fn urgent(&mut self, _: &SessionKey) {}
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

fn reading(text: &str, token: &str) -> Draft {
    Draft {
        reading: Some(token.into()),
        ..draft(text)
    }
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

/// A message of pictures alone is dropped at a start, and the resume it carried is not.
#[test]
fn a_resume_dropped_with_its_pictures_at_a_start_goes_to_the_next_message() {
    let (dir, kept, outbox) = outbox();
    let pictures = Draft {
        resume: Some(Resume::default()),
        ..reading("", "t1")
    };
    outbox.with(|held| held.push(&key("s1"), pictures));
    push(&outbox, "s1", "words");
    outbox.sync();
    drop(outbox);

    let again = Outbox::load(kept, dir.path().join("cache"), runtime());

    let next = again
        .with(|held| held.begin(&key("s1")))
        .expect("a message to send");
    assert_eq!(next.text, "words");
    assert!(next.resume.is_some_and(|resume| !resume.resumed));
}

fn entry(kind: AgentEntryKind, text: &str) -> AgentEntry {
    AgentEntry {
        kind,
        text: text.into(),
        tool: None,
        sent_at: None,
        fold: None,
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
