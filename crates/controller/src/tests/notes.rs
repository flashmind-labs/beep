use super::*;
use beep_proto::SessionId;
use tempfile::TempDir;

fn key(question: Option<u32>) -> AgentNoticeKey {
    AgentNoticeKey {
        machine_id: "m1".into(),
        agent: "codex".into(),
        session: SessionId::from("s1"),
        question,
        machine_name: "build-box".into(),
    }
}

fn notice(body: &str) -> Notice {
    Notice {
        title: "acme/widget: Fix the tests".into(),
        body: body.into(),
        session_id: String::new(),
        cwd: "/srv/widget".into(),
    }
}

fn notes(dir: &TempDir) -> Notes {
    Notes::load(dir.path().to_path_buf())
}

fn session() -> SessionKey {
    ("m1".into(), "s1".into())
}

#[test]
fn a_read_on_another_app_reads_it_here_and_a_later_turn_is_news() {
    let dir = TempDir::new().unwrap();
    let (here, there) = (notes(&dir), notes(&dir));
    let done = notice("All green");
    here.agent_notice(&key(None), &done, false);
    there.agent_notice(&key(None), &done, false);

    let read = there.read(&[key(None).to_string()]).read;
    assert!(here.shared_reads(read.into_iter().collect()));
    assert!(here.list().iter().all(|note| note.read));

    // The same session says something else: its note is unread under the same id.
    let (_, note) = here.agent_notice(&key(None), &notice("One test fails"), false);
    assert!(note.unwrap().unread());
    assert_eq!(here.list().len(), 1);
}

#[test]
fn the_digest_is_what_released_apps_share() {
    let note = Note {
        text: "All green".into(),
        ..Note::new(NoteKind::Finished, "id".into(), "Fix".into(), "box".into())
    };
    assert_eq!(note.mark().1, digest(&["Finished", "Fix", "All green"]));
}

#[test]
fn a_question_goes_once_the_session_asks_another_or_none() {
    let dir = TempDir::new().unwrap();
    let notes = notes(&dir);
    notes.agent_notice(&key(Some(1)), &notice("Run the tests?"), false);
    notes.agent_notice(&key(Some(2)), &notice("Push it?"), false);
    assert_eq!(notes.list().len(), 1);
    assert_eq!(notes.list()[0].text, "Push it?");

    assert!(!notes.settle_questions(&session(), Some(2)));
    assert!(notes.settle_questions(&session(), None));
    assert!(notes.list().is_empty());
}

#[test]
fn a_turn_that_ends_on_screen_makes_no_note_and_is_read_everywhere() {
    let dir = TempDir::new().unwrap();
    let notes = notes(&dir);
    let window = Uuid::new_v4();
    notes.agent_notice(&key(None), &notice("First"), false);
    let opened = notes.show(window, Some(session()));
    assert_eq!(opened.read.len(), 1);
    assert!(notes.list().is_empty());

    let (changed, note) = notes.agent_notice(&key(None), &notice("Second"), false);
    assert!(note.is_none() && notes.list().is_empty());
    assert_eq!(changed.read.len(), 1);

    // A question still waits, already read.
    let (_, asked) = notes.agent_notice(&key(Some(1)), &notice("Push it?"), false);
    assert!(asked.unwrap().read);

    notes.show(window, None);
    let (_, note) = notes.agent_notice(&key(None), &notice("Third"), false);
    assert!(note.unwrap().unread());
}

#[test]
fn a_run_told_by_two_machines_is_one_note() {
    let dir = TempDir::new().unwrap();
    let notes = notes(&dir);
    let run = || {
        Note::new(
            NoteKind::Run,
            "run:acme/widget:github.com:7".into(),
            "Build failed on main".into(),
            "acme/widget".into(),
        )
    };
    assert!(notes.put_once(run()).is_some());
    assert!(notes.put_once(run()).is_none());
}

#[test]
fn notes_are_kept_for_a_month_and_read_back() {
    let dir = TempDir::new().unwrap();
    let kept = notes(&dir);
    let at = |id: usize, at_ms| Note {
        at_ms,
        ..Note::new(
            NoteKind::Offline,
            format!("machine:{id}"),
            format!("{id} went offline"),
            id.to_string(),
        )
    };
    kept.put(at(0, now_ms() - MAX_AGE_MS - 1000));
    for id in 1..=KEEP + 5 {
        kept.put(at(id, now_ms()));
    }
    assert_eq!(kept.list().len(), KEEP);
    assert!(kept.finish(|note| note.id == format!("machine:{KEEP}")));
    kept.save().unwrap();

    let read = notes(&dir);
    assert_eq!(read.list(), kept.list());
    assert_eq!(
        read.dismiss(&[format!("machine:{}", KEEP + 1)]).read.len(),
        1
    );
}

fn marked(url: &str, review_requested: bool) -> Marked {
    Marked {
        host: "git.example.com".into(),
        repo: "acme/widget".into(),
        number: 7,
        title: "Add a cache".into(),
        url: url.into(),
        updated_ms: 5,
        review_requested,
        assigned: false,
    }
}

#[test]
fn a_request_is_news_only_after_the_first_read_of_its_host() {
    let dir = TempDir::new().unwrap();
    let notes = notes(&dir);
    let answered = ["git.example.com".to_owned()];
    let old = marked("https://git.example.com/1", true);
    let new = marked("https://git.example.com/2", true);

    assert_eq!(
        notes.asked(std::slice::from_ref(&old), &answered),
        Asked::default()
    );

    // A host that did not answer neither raises nor clears.
    assert_eq!(notes.asked(&[], &[]), Asked::default());

    let Asked { raised, cleared } = notes.asked(std::slice::from_ref(&new), &answered);
    assert_eq!(raised, [(Flag::Review, new.clone())]);
    assert_eq!(cleared, [(Flag::Review, old.url)]);

    notes.set_forge(false);
    let third = marked("https://git.example.com/3", true);
    let Asked { raised, cleared } = notes.asked(&[third], &answered);
    assert!(raised.is_empty());
    assert_eq!(cleared, [(Flag::Review, new.url)]);
}

#[test]
fn the_list_of_the_app_before_is_taken_over_and_left_alone() {
    let dir = TempDir::new().unwrap();
    let old = serde_json::json!([
        {"id": key(Some(3)).to_string(), "kind": "asks", "title": "Fix", "text": "Run it?",
         "html": "", "source": "build-box", "at": now_ms(), "read": false, "done": false,
         "target": {"agent": {"kind": "agent"}}, "allow_deny": true},
        {"id": "run:acme/widget:git:1", "kind": "run", "title": "Build failed", "text": "ci #1",
         "source": "acme/widget", "at": 5, "read": true, "done": false,
         "target": {"projects": {"project": "acme/widget"}}},
        {"id": "move:s2:9", "kind": "move_failed", "title": "Moving a session to gpu-box failed",
         "text": "", "source": "acme/widget", "at": 4, "read": true, "done": false,
         "target": {"agent": {"kind": "agent", "machine_id": "m2", "id": "s2"}}},
        {"id": "x", "kind": "from_the_future", "title": "", "text": "", "source": "",
         "at": 5, "read": false, "done": false, "target": null},
    ]);
    let path = dir.path().join(BEFORE);
    std::fs::write(&path, old.to_string()).unwrap();

    let kept = notes(&dir);
    let list = kept.list();
    assert_eq!(list.len(), 3);
    assert_eq!(
        list[2].target,
        Some(NoteTarget::Session {
            machine_id: "m2".into(),
            session_id: "s2".into()
        })
    );
    assert!(list[0].allow_deny);
    assert!(
        matches!(&list[0].target, Some(NoteTarget::Session { session_id, .. }) if session_id == "s1")
    );
    assert_eq!(
        list[1].target,
        Some(NoteTarget::Project("acme/widget".into()))
    );

    kept.save().unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), old.to_string());
}

#[test]
fn an_answer_settles_only_its_own_question() {
    let dir = TempDir::new().unwrap();
    let notes = notes(&dir);
    notes.agent_notice(&key(Some(1)), &notice("First?"), true);
    notes.agent_notice(&key(Some(2)), &notice("Second?"), true);

    assert!(!notes.answered(&key(Some(1)).to_string()));
    assert_eq!(notes.list().len(), 1);
    assert!(notes.answered(&key(Some(2)).to_string()));
}
