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

#[test]
fn a_list_pushed_during_a_take_does_not_bring_the_taken_row_back() {
    let key = ("build-box".to_owned(), "s1".to_owned());
    let mut steers = Steers::default();
    sent(&mut steers, "one");
    sent(&mut steers, "two");

    let take = steers
        .take(&key, queue(&["a prompt", "one", "two"]), 2, true)
        .expect("own steer");
    assert_eq!(take.queue, queue(&["one", "a prompt"]));
    assert_eq!(take.waiting, Some(queue(&["two", "one"])));

    let stale = queue(&["a prompt", "one", "two"]);
    assert_eq!(steers.shown(&key, stale.clone()), take.queue);
    // A second take counts the rows on screen, not those of the node.
    let second = steers
        .take(&key, take.queue.clone(), 0, false)
        .expect("joins the drop");
    assert_eq!(second.queue, queue(&["a prompt"]));
    assert_eq!(second.waiting, None);

    assert_eq!(steers.refused(&key), Some(stale.clone()));
    assert_eq!(steers.shown(&key, stale.clone()), stale);
}

#[test]
fn a_queued_prompt_cannot_be_taken() {
    let key = ("build-box".to_owned(), "s1".to_owned());
    let mut steers = Steers::default();
    sent(&mut steers, "one");

    assert!(
        steers
            .take(&key, queue(&["a prompt", "one"]), 0, true)
            .is_none()
    );
    assert_eq!(steers.newest(&key, &queue(&["one", "a prompt"])), Some(0));
}
