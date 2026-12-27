use super::*;

fn sent(steers: &mut Steers, text: &str) {
    steers.record(&SendPromptRequest {
        machine_id: "build-box".into(),
        session_id: "s1".into(),
        text: text.into(),
        images: Vec::new(),
    });
}

fn queue(entries: &[&str]) -> Vec<String> {
    entries.iter().map(|&entry| entry.to_owned()).collect()
}

fn key() -> Key {
    ("build-box".to_owned(), "s1".to_owned())
}

#[test]
fn a_list_pushed_during_a_take_does_not_bring_the_taken_row_back() {
    let mut steers = Steers::default();
    sent(&mut steers, "one");
    sent(&mut steers, "two");

    let take = steers
        .take(&key(), queue(&["one", "two"]), 1, true)
        .expect("own steer");
    assert_eq!(take.queue, queue(&["one"]));
    assert_eq!(take.waiting, Some(queue(&["two", "one"])));

    let stale = queue(&["one", "two"]);
    assert_eq!(steers.shown(&key(), stale.clone()), take.queue);
    // A second take counts the rows on screen, not those of the node.
    let second = steers
        .take(&key(), take.queue.clone(), 0, false)
        .expect("joins the drop");
    assert_eq!(second.queue, queue(&[]));
    assert_eq!(second.waiting, None);

    assert_eq!(steers.refused(&key()), Some(stale.clone()));
    assert_eq!(steers.shown(&key(), stale.clone()), stale);
}

#[test]
fn nothing_is_taken_while_another_app_has_a_message_in_the_queue() {
    let mut steers = Steers::default();
    sent(&mut steers, "one");
    let held = queue(&["theirs", "one"]);

    assert!(steers.shares_queue(&key(), &held, 1));
    assert!(!steers.shares_queue(&key(), &held, 0), "not ours to take");
    assert!(steers.take(&key(), held, 1, true).is_none());
    assert!(!steers.shares_queue(&key(), &queue(&["one"]), 0));
}

#[test]
fn a_message_sent_during_a_take_waits_and_can_be_taken_after() {
    let mut steers = Steers::default();
    sent(&mut steers, "one");
    steers
        .take(&key(), queue(&["one"]), 0, false)
        .expect("own steer");

    sent(&mut steers, "after");
    assert!(steers.taking(&key()));
    assert_eq!(steers.shown(&key(), queue(&["one"])), queue(&["after"]));

    steers.dropped(&key());
    steers.finish(&key());
    assert!(!steers.taking(&key()));
    assert_eq!(steers.newest(&key(), &queue(&["after"])), Some(0));
}

#[test]
fn a_lost_answer_gives_every_message_back() {
    let mut steers = Steers::default();
    sent(&mut steers, "one");
    sent(&mut steers, "two");
    steers
        .take(&key(), queue(&["one", "two"]), 1, true)
        .expect("own steer");

    let words: Vec<String> = steers
        .lost(&key())
        .into_iter()
        .map(|steer| steer.words)
        .collect();
    assert_eq!(words, ["two", "one"]);
    assert!(!steers.taking(&key()));
}
